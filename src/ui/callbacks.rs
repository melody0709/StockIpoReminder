use super::*;

/// 还款类提醒支持「本期已还」。
pub(crate) fn is_payment_reminder_kind(kind: &str) -> bool {
    matches!(
        kind,
        "credit_card" | "mortgage" | "auto_loan" | "credit_loan" | "online_loan"
    )
}

/// 「打开」按钮进入还款页的类型；`payment` 是旧版本提醒遗留的分类，只用于兼容跳转。
pub(crate) fn opens_payment_page(kind: &str) -> bool {
    is_payment_reminder_kind(kind) || kind == "payment"
}

pub(crate) fn wire_reminder_callbacks(
    reminder: &ReminderWindow,
    main_window: &MainWindow,
    runtime: RuntimeHandle,
) {
    let reminder_weak = reminder.as_weak();
    let main_weak = main_window.as_weak();
    let details_runtime = runtime.clone();
    reminder.on_open_details(move |event_id| {
        if let Some(reminder) = reminder_weak.upgrade() {
            let _ = reminder.hide();
        }
        if let Some(main_window) = main_weak.upgrade() {
            main_window.set_active_page(0);
            show_and_repaint(&main_window);
            if !event_id.is_empty() {
                show_event_details(&main_window, &details_runtime, event_id.as_str());
            }
        }
        details_runtime.notify_ui();
    });

    let reminder_weak = reminder.as_weak();
    let main_weak = main_window.as_weak();
    let ack_runtime = runtime.clone();
    reminder.on_request_acknowledgement(move |event_id, event_version| {
        if let Some(reminder) = reminder_weak.upgrade() {
            let _ = reminder.hide();
        }
        if let Some(main_window) = main_weak.upgrade() {
            main_window.set_confirmation_is_revoke(false);
            main_window.set_confirmation_event_id(event_id);
            main_window.set_confirmation_event_version(event_version);
            main_window.set_confirmation_title("二次确认：已经提交申购委托？".into());
            main_window.set_confirmation_body(
                "请确认已经在券商客户端提交申购委托。本程序不会检查委托是否受理或成功；确认后停止申购日重复提醒，并按已启用设置安排中签、缴款和上市日提示。".into(),
            );
            main_window.set_show_confirmation(true);
            show_and_repaint(&main_window);
        }
        ack_runtime.notify_ui();
    });

    let reminder_weak = reminder.as_weak();
    let main_weak = main_window.as_weak();
    let finance_runtime = runtime.clone();
    reminder.on_open_finance(move |kind, source_id| {
        if let Some(reminder) = reminder_weak.upgrade() {
            let _ = reminder.hide();
        }
        if let Some(main_window) = main_weak.upgrade() {
            let is_payment = opens_payment_page(kind.as_str());
            main_window.set_active_page(if is_payment { 5 } else { 4 });
            if is_payment {
                // 表单展开时列表是互斥隐藏的；从提醒跳转必须回到可定位的账户列表。
                main_window.set_credit_form_visible(false);
            }
            main_window.set_credit_highlight_id(
                if is_payment && !source_id.is_empty() {
                    source_id.to_string()
                } else {
                    String::new()
                }
                .into(),
            );
            show_and_repaint(&main_window);
            let _ = refresh_finance_ui(&main_window, &finance_runtime);
        }
        // 和其它提醒出口保持一致：窗口已隐藏，必须唤醒一次让排队的提醒接着显示，
        // 否则 B 会一直卡在队列里，短时效的逆回购提醒可能直接过期。
        finance_runtime.notify_ui();
    });

    let reminder_weak = reminder.as_weak();
    let action_runtime = runtime.clone();
    let action_main = main_window.as_weak();
    reminder.on_request_finance_action(move |kind, source_id, cycle_key, event_date| {
        if let Some(reminder) = reminder_weak.upgrade() {
            let _ = reminder.hide();
        }
        let is_payment = is_payment_reminder_kind(kind.as_str());
        let result = match kind.as_str() {
            // 逆回购的「今日已处理」必须写在提醒自己的日期上：弹窗可以跨日保留，
            // 若用点击当天，周五的弹窗拖到周一才点就会把周一整天标成已处理。
            "reverse_repo" => {
                repo_ack_date(event_date.as_str(), crate::core::now_china().date_naive())
                    .and_then(|date| action_runtime.set_repo_day_acked(date, true))
            }
            "credit_card" | "mortgage" | "auto_loan" | "credit_loan" | "online_loan" => {
                action_runtime.mark_payment_account_paid(&source_id, &cycle_key)
            }
            _ => Err(anyhow::anyhow!("不支持的理财提醒类型：{kind}")),
        };
        let save_succeeded = result.is_ok();
        if let Some(main_window) = action_main.upgrade() {
            if let Err(error) = result {
                main_window.set_status_text(format!("保存提醒处理状态失败：{error:#}").into());
            }
            if is_payment {
                main_window.set_credit_form_visible(false);
            }
            main_window.set_credit_highlight_id(
                if is_payment && !source_id.is_empty() {
                    source_id.to_string()
                } else {
                    String::new()
                }
                .into(),
            );
            let _ = refresh_finance_ui(&main_window, &action_runtime);
            main_window.set_active_page(if is_payment { 5 } else { 4 });
            if !save_succeeded {
                show_and_repaint(&main_window);
            }
        }
        action_runtime.notify_ui();
    });

    let reminder_weak = reminder.as_weak();
    let dismiss_runtime = runtime.clone();
    reminder.on_dismiss(move || {
        if let Some(reminder) = reminder_weak.upgrade() {
            let _ = reminder.hide();
        }
        dismiss_runtime.notify_ui();
    });
}

pub(crate) fn wire_callbacks(
    ui: &MainWindow,
    reminder_window: &ReminderWindow,
    runtime: RuntimeHandle,
    data_root: PathBuf,
    update_controller: Arc<UpdateController>,
    crash_upload_busy: Arc<AtomicBool>,
    secondary_notification_busy: Arc<AtomicBool>,
    #[cfg(windows)] tray: Arc<native_tray::NativeTray>,
) {
    let ui_write_busy = Arc::new(AtomicBool::new(false));
    let diagnostics_busy = Arc::new(AtomicBool::new(false));

    wire_settings_callbacks(
        ui,
        runtime.clone(),
        data_root.clone(),
        Arc::clone(&ui_write_busy),
    );
    wire_task_callbacks(ui, runtime.clone(), Arc::clone(&ui_write_busy));
    wire_finance_callbacks(ui, runtime.clone());
    wire_diagnostic_callbacks(ui, runtime.clone(), data_root.clone(), diagnostics_busy);
    #[cfg(windows)]
    wire_notification_callbacks(ui, reminder_window, runtime.clone(), Arc::clone(&tray));
    #[cfg(not(windows))]
    wire_notification_callbacks(ui, reminder_window, runtime.clone());
    wire_update_callbacks(ui, update_controller);
    wire_crash_callbacks(ui, data_root.clone(), crash_upload_busy);
    wire_secondary_callbacks(ui, data_root.clone(), runtime, secondary_notification_busy);
    wire_application_callbacks(ui, data_root);
}

pub(crate) fn save_settings_with_rollback(
    runtime: &RuntimeHandle,
    data_root: &std::path::Path,
    settings: &AppSettings,
    secondary_secret: Option<&str>,
) -> Result<()> {
    let previous = runtime.settings()?;
    let secret_snapshot = secondary_notification::snapshot_secret(data_root)?;
    let executable = env::current_exe()?;
    let auto_start_snapshot = windows_integration::auto_start_registered(data_root)?;

    if let Some(secret) = secondary_secret {
        secondary_notification::save_secret(
            data_root,
            settings.secondary_notification_provider,
            secret,
        )?;
    }
    if settings.secondary_notification_enabled
        && !secondary_notification::configured(data_root, settings)
    {
        let error = anyhow::anyhow!("启用第二通知通道前必须保存与当前服务商匹配的有效凭据");
        return Err(with_rollback_errors(
            error,
            [secondary_notification::restore_secret(
                data_root,
                &secret_snapshot,
            )],
        ));
    }

    if let Err(error) = runtime.save_settings(settings) {
        return Err(with_rollback_errors(
            error.context("无法提交应用设置和提醒计划"),
            [secondary_notification::restore_secret(
                data_root,
                &secret_snapshot,
            )],
        ));
    }

    if let Err(error) =
        windows_integration::set_auto_start(settings.auto_start_enabled, &executable, data_root)
    {
        return Err(with_rollback_errors(
            error.context("无法提交开机自启动设置"),
            [
                runtime.save_settings(&previous),
                secondary_notification::restore_secret(data_root, &secret_snapshot),
                windows_integration::set_auto_start(auto_start_snapshot, &executable, data_root),
            ],
        ));
    }
    Ok(())
}

pub(crate) fn clear_secondary_notification_with_rollback(
    runtime: &RuntimeHandle,
    data_root: &std::path::Path,
) -> Result<()> {
    let previous = runtime.settings()?;
    let secret_snapshot = secondary_notification::snapshot_secret(data_root)?;
    let mut disabled = previous.clone();
    disabled.secondary_notification_enabled = false;
    runtime
        .save_settings(&disabled)
        .context("无法停止第二通知通道")?;
    if let Err(error) = secondary_notification::clear_secret(data_root) {
        return Err(with_rollback_errors(
            error,
            [
                runtime.save_settings(&previous),
                secondary_notification::restore_secret(data_root, &secret_snapshot),
            ],
        ));
    }
    Ok(())
}

pub(crate) fn with_rollback_errors<const N: usize>(
    primary: anyhow::Error,
    rollbacks: [Result<()>; N],
) -> anyhow::Error {
    let failures = rollbacks
        .into_iter()
        .filter_map(Result::err)
        .map(|error| format!("{error:#}"))
        .collect::<Vec<_>>();
    if failures.is_empty() {
        primary
    } else {
        anyhow::anyhow!("{primary:#}；回滚未完全成功：{}", failures.join("；"))
    }
}
