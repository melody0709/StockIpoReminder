use chrono::{NaiveDate, NaiveTime};
use slint::SharedString;

use super::*;
use crate::finance::{
    BANK_REGISTRY, PaymentAccount, PaymentAccountKind, RepoSettings, account_icon, bank_definition,
    bank_icon, cycle_after, cycle_at_least, cycle_before, cycle_key, due_on_for_cycle,
    first_tracked_cycle, format_cny, format_cny_auto, normalize_lead_days, parse_cycle,
    status_for_account, undo_window_open, validate_payment_account,
};

pub(crate) fn refresh_finance_ui(ui: &MainWindow, runtime: &RuntimeHandle) -> bool {
    if !runtime.is_ready() {
        return false;
    }
    let now = crate::core::now_china();
    let settings = match runtime.repo_settings() {
        Ok(value) => value,
        Err(error) => {
            ui.set_repo_error(format!("读取逆回购设置失败：{error:#}").into());
            return false;
        }
    };
    let calendar = crate::finance::TradingCalendar::builtin();
    let today = now.date_naive();
    let acked = runtime.repo_day_acked(today).unwrap_or(false);
    // 只在不处于「已修改未保存」时把数据库值回填到表单：这个函数也会被后台状态刷新调用，
    // 无条件回填会把用户正在改的开关和时间覆盖成旧值。
    if !ui.get_repo_form_dirty() {
        ui.set_repo_enabled(settings.enabled);
        ui.set_repo_primary_enabled(settings.primary.is_some());
        ui.set_repo_primary_time(
            settings
                .primary
                .unwrap_or(crate::finance::REPO_PRIMARY_DEFAULT)
                .format("%H:%M")
                .to_string()
                .into(),
        );
        ui.set_repo_fallback_enabled(settings.fallback.is_some());
        ui.set_repo_fallback_time(
            settings
                .fallback
                .unwrap_or(crate::finance::REPO_FALLBACK_DEFAULT)
                .format("%H:%M")
                .to_string()
                .into(),
        );
    }
    ui.set_repo_acked(acked);
    let status = crate::finance::status_text(now, &settings, calendar, |date| {
        runtime.repo_day_acked(date).unwrap_or(false)
    });
    ui.set_repo_status(status.into());
    ui.set_repo_status_detail(
        format!(
            "主提醒 {}；兜底 {}；今天{}。",
            settings
                .primary
                .map(|value| value.format("%H:%M").to_string())
                .unwrap_or_else(|| "关闭".into()),
            settings
                .fallback
                .map(|value| value.format("%H:%M").to_string())
                .unwrap_or_else(|| "关闭".into()),
            if calendar.is_trading_day(today) == Some(true) {
                "是交易日"
            } else if calendar.is_trading_day(today) == Some(false) {
                "休市"
            } else {
                "不在日历覆盖范围"
            }
        )
        .into(),
    );
    let days_left = calendar.days_until_coverage_end(today);
    ui.set_repo_calendar_warning(days_left < 60 || calendar.is_trading_day(today).is_none());
    ui.set_repo_calendar_text(
        format!(
            "{}；{}。覆盖剩余 {} 天。",
            calendar.coverage_text(),
            calendar.source(),
            days_left.max(0)
        )
        .into(),
    );

    let accounts = match runtime.payment_accounts() {
        Ok(value) => value,
        Err(error) => {
            ui.set_credit_error(format!("读取还款账户失败：{error:#}").into());
            ui.set_status_text(format!("读取还款账户失败：{error:#}").into());
            return false;
        }
    };
    install_form_models(ui, editing_unknown_bank(ui, &accounts));

    let mut entries = Vec::new();
    let mut pending = 0usize;
    let mut overdue = 0usize;
    let mut next: Option<NaiveDate> = None;

    let current_cycle = cycle_key(today);
    let mut total_pending_amount = 0.0;
    let mut total_paid_amount = 0.0;
    let mut paid_count = 0usize;
    let mut pending_count = 0usize;
    let mut has_amount_count = 0usize;
    let mut no_amount_count = 0usize;

    for account in &accounts {
        let payment_state = runtime
            .payment_account_settled(&account.id)
            .and_then(|settled| {
                runtime
                    .payment_account_paid_amount(&account.id, &current_cycle)
                    .map(|amount| (settled, amount))
            });
        let (settled, paid_amount_for_current_cycle) = match payment_state {
            Ok(value) => value,
            Err(error) => {
                ui.set_credit_error(format!("读取还款记录失败：{error:#}").into());
                ui.set_status_text(format!("读取还款记录失败：{error:#}").into());
                return false;
            }
        };
        let status = status_for_account(account, settled.as_deref(), today);
        let active = account.enabled && account.closed_at.is_none();
        if active {
            pending = pending.saturating_add(1);
            if status.overdue_days > 0 {
                overdue = overdue.saturating_add(1);
            }
            if let Some(due) = status.next_due
                && next.is_none_or(|current| due < current)
            {
                next = Some(due);
            }
        }
        let can_pay = active && status.next_cycle.is_some();
        let can_undo = undo_window_open(settled.as_deref(), today);
        let closed = account.closed_at.is_some();
        let final_cycle_text = if account.kind.is_loan() {
            account
                .final_cycle
                .as_deref()
                .map(|cycle| format!("结束还款月 {cycle}（含）"))
                .unwrap_or_else(|| "未设置结束月".to_owned())
        } else {
            String::new()
        };

        let in_month_scope = account.enabled
            && account.closed_at.is_none()
            && !cycle_before(&current_cycle, &account.first_tracked_cycle)
            && account
                .final_cycle
                .as_deref()
                .is_none_or(|fc| !cycle_after(&current_cycle, fc));

        let is_current_cycle_paid = settled
            .as_deref()
            .is_some_and(|s| cycle_at_least(s, &current_cycle));

        // 信用卡「本期金额」只对填写时的账期有效；跨月后旧金额不能继续计入本月汇总。
        let amount_for_current_cycle = account
            .amount
            .filter(|_| account.amount_matches_cycle(&current_cycle));
        let credit_amount_stale = account.kind == PaymentAccountKind::CreditCard
            && account.amount.is_some()
            && !cycle_before(&current_cycle, &account.first_tracked_cycle)
            && !account.amount_matches_cycle(&current_cycle);

        if in_month_scope {
            if is_current_cycle_paid {
                paid_count = paid_count.saturating_add(1);
                if let Some(amt) = paid_amount_for_current_cycle {
                    total_paid_amount += amt;
                    has_amount_count = has_amount_count.saturating_add(1);
                } else {
                    no_amount_count = no_amount_count.saturating_add(1);
                }
            } else {
                pending_count = pending_count.saturating_add(1);
                if let Some(amt) = amount_for_current_cycle {
                    total_pending_amount += amt;
                    has_amount_count = has_amount_count.saturating_add(1);
                } else {
                    no_amount_count = no_amount_count.saturating_add(1);
                }
            }
        }

        let amount_label = if account.kind == PaymentAccountKind::CreditCard {
            if credit_amount_stale {
                account.amount_cycle.as_deref().unwrap_or("账期待确认")
            } else {
                "本期"
            }
        } else {
            "每期"
        };
        let (amount_text, amount_tone) = if closed {
            let text = if let Some(total) = account.total_amount {
                format!("贷款已结清 · 借款 {}", format_cny_auto(total))
            } else {
                "贷款已全部结清".to_owned()
            };
            (text, 2)
        } else if !account.enabled {
            let text = if let Some(amt) = account.amount {
                if let Some(total) = account.total_amount {
                    format!(
                        "{amount_label} {} · 借款 {}",
                        format_cny(amt),
                        format_cny_auto(total)
                    )
                } else {
                    format!("{amount_label} {}", format_cny(amt))
                }
            } else if let Some(total) = account.total_amount {
                format!("借款 {}", format_cny_auto(total))
            } else {
                String::new()
            };
            (text, 2)
        } else if status.next_cycle.is_none() && account.final_cycle.is_some() {
            let text = if let Some(amt) = account.amount {
                if let Some(total) = account.total_amount {
                    format!(
                        "周期已结束 · {amount_label} {} · 借款 {}",
                        format_cny(amt),
                        format_cny_auto(total)
                    )
                } else {
                    format!("周期已结束 · {amount_label} {}", format_cny(amt))
                }
            } else if let Some(total) = account.total_amount {
                format!("周期已结束 · 借款 {}", format_cny_auto(total))
            } else {
                "还款周期已结束".to_owned()
            };
            (text, 2)
        } else if is_current_cycle_paid {
            let text = if let Some(amt) = paid_amount_for_current_cycle {
                if let Some(total) = account.total_amount {
                    format!(
                        "✓ 本期已还 {} · 借款 {}",
                        format_cny(amt),
                        format_cny_auto(total)
                    )
                } else {
                    format!("✓ 本期已还 {}", format_cny(amt))
                }
            } else if let Some(total) = account.total_amount {
                format!("✓ 本期已还 · 借款 {}", format_cny_auto(total))
            } else {
                "✓ 本期已还".to_owned()
            };
            (text, 1)
        } else if credit_amount_stale {
            let text = if let Some(total) = account.total_amount {
                format!(
                    "本期待填写 · {amount_label} {} · 借款 {}",
                    format_cny(account.amount.unwrap_or_default()),
                    format_cny_auto(total)
                )
            } else {
                format!(
                    "本期待填写 · {amount_label} {}",
                    format_cny(account.amount.unwrap_or_default())
                )
            };
            (text, 0)
        } else if let Some(amt) = account.amount {
            let text = if let Some(total) = account.total_amount {
                format!(
                    "{amount_label} {} · 借款 {}",
                    format_cny(amt),
                    format_cny_auto(total)
                )
            } else {
                format!("{amount_label} {}", format_cny(amt))
            };
            (text, 0)
        } else if let Some(total) = account.total_amount {
            (format!("借款 {}", format_cny_auto(total)), 0)
        } else {
            (String::new(), 0)
        };

        let effective_bank_id = account
            .bank_id
            .as_deref()
            .or_else(|| crate::finance::infer_institution_from_alias(&account.alias).map(|b| b.id));

        entries.push((
            status.next_due,
            closed,
            CreditCardRow {
                id: account.id.clone().into(),
                alias: account.alias.clone().into(),
                account_kind: account.kind.label().into(),
                bank: account.bank_display_name().into(),
                bank_icon: account_icon(
                    effective_bank_id,
                    account.kind,
                    account.bank_name.as_deref(),
                ),
                amount_text: amount_text.into(),
                amount_tone,
                due_text: status
                    .next_due
                    .map(|due| due.format("%Y-%m-%d").to_string())
                    .unwrap_or_else(|| "无待还款日期".to_owned())
                    .into(),
                status_text: status.label.clone().into(),
                status_tone: status.tone,
                lead_text: format!(
                    "提前 {}",
                    account
                        .lead_days
                        .iter()
                        .map(|days| if *days == 0 {
                            "当天".to_owned()
                        } else {
                            format!("{days} 天")
                        })
                        .collect::<Vec<_>>()
                        .join(" / ")
                )
                .into(),
                remind_text: format!(
                    "{} 提醒{}",
                    account.remind_time.format("%H:%M"),
                    overdue_reminder_note(account.overdue_enabled)
                )
                .into(),
                final_cycle_text: final_cycle_text.into(),
                cycle_key: status.next_cycle.unwrap_or_default().into(),
                enabled: account.enabled,
                can_pay,
                can_undo,
                is_loan: account.kind.is_loan(),
                closed,
            },
        ));
    }
    entries.sort_by(|left, right| {
        left.1
            .cmp(&right.1)
            .then_with(|| left.0.cmp(&right.0))
            .then_with(|| left.2.alias.cmp(&right.2.alias))
    });
    let rows = entries
        .into_iter()
        .map(|(_, _, row)| row)
        .collect::<Vec<_>>();
    ui.set_credit_cards(ModelRc::from(Rc::new(VecModel::from(rows))));

    let summary = format_monthly_summary(
        accounts.len(),
        pending,
        has_amount_count,
        no_amount_count,
        pending_count,
        paid_count,
        overdue,
        total_pending_amount,
        total_paid_amount,
        next,
    );
    ui.set_credit_summary(summary.into());
    true
}

/// 列表卡片与编辑表单共用的逾期提醒文案，避免两处说法不一致。
pub(crate) fn overdue_reminder_note(overdue_enabled: bool) -> &'static str {
    if overdue_enabled {
        " · 逾期后每天提醒"
    } else {
        ""
    }
}

pub(crate) fn format_monthly_summary(
    total_accounts: usize,
    active_count: usize,
    has_amount_count: usize,
    no_amount_count: usize,
    pending_count: usize,
    paid_count: usize,
    overdue: usize,
    total_pending_amount: f64,
    total_paid_amount: f64,
    next: Option<NaiveDate>,
) -> String {
    let total_active_in_scope = paid_count + pending_count;
    let total_due_amount = total_pending_amount + total_paid_amount;

    if total_accounts == 0 {
        "暂无还款提醒".to_owned()
    } else if has_amount_count > 0 {
        // 逾期提示优先：即使本月范围内的账户都已还清，也不能把仍在逾期的旧账盖掉。
        if overdue > 0 {
            if pending_count == 0 {
                if no_amount_count > 0 {
                    format!(
                        "{} 项已逾期 · 本月已还 {} (另 {} 项未填金额)",
                        overdue,
                        format_cny(total_paid_amount),
                        no_amount_count
                    )
                } else {
                    format!(
                        "{} 项已逾期 · 本月已还 {} · {} 项已还",
                        overdue,
                        format_cny(total_paid_amount),
                        paid_count
                    )
                }
            } else if no_amount_count > 0 {
                format!(
                    "{} 项已逾期 · 本月待还 {} (另 {} 项未填金额) · 已还 {}",
                    overdue,
                    format_cny(total_pending_amount),
                    no_amount_count,
                    format_cny(total_paid_amount)
                )
            } else {
                format!(
                    "{} 项已逾期 · 本月待还 {} · 已还 {} (本月应还 {})",
                    overdue,
                    format_cny(total_pending_amount),
                    format_cny(total_paid_amount),
                    format_cny(total_due_amount)
                )
            }
        } else if pending_count == 0 && total_active_in_scope > 0 {
            if no_amount_count == 0 {
                format!(
                    "本月已全部结清 {} · {} 项已还",
                    format_cny(total_paid_amount),
                    paid_count
                )
            } else {
                format!(
                    "本月已全部结清 {} (另 {} 项未填金额) · {} 项已还",
                    format_cny(total_paid_amount),
                    no_amount_count,
                    paid_count
                )
            }
        } else if no_amount_count > 0 {
            format!(
                "本月待还 {} (另 {} 项未填金额) · 已还 {} · 共 {} 项启用",
                format_cny(total_pending_amount),
                no_amount_count,
                format_cny(total_paid_amount),
                total_active_in_scope
            )
        } else {
            format!(
                "本月待还 {} · 已还 {} (本月应还 {} · {} 项启用)",
                format_cny(total_pending_amount),
                format_cny(total_paid_amount),
                format_cny(total_due_amount),
                total_active_in_scope
            )
        }
    } else if overdue > 0 {
        format!("{overdue} 项已逾期 · 共 {active_count} 项启用")
    } else if let Some(next) = next {
        format!(
            "{active_count} 项启用 · 最近还款 {}",
            next.format("%Y-%m-%d")
        )
    } else {
        "所有还款提醒已暂停或结束".to_owned()
    }
}

fn parse_time(value: &str) -> Result<NaiveTime> {
    NaiveTime::parse_from_str(value.trim(), "%H:%M")
        .map_err(|_| anyhow::anyhow!("时间格式应为 HH:mm"))
}

pub(crate) fn parse_optional_amount(raw: &str) -> Result<Option<f64>> {
    let clean = raw
        .trim()
        .trim_start_matches(['¥', '￥', '$'])
        .trim()
        .trim_end_matches(['元', ' '])
        .trim()
        .replace(',', "");
    if clean.is_empty() {
        return Ok(None);
    }
    let val: f64 = clean
        .parse()
        .map_err(|_| anyhow::anyhow!("金额格式不正确，请输入有效数字"))?;
    if !val.is_finite() || val < 0.0 || val > 100_000_000.0 {
        anyhow::bail!("金额必须在 0 到 100,000,000 之间");
    }
    let rounded = (val * 100.0).round() / 100.0;
    Ok(Some(rounded))
}

pub(crate) fn format_amount_for_input(v: f64) -> String {
    let rounded = (v * 100.0).round() / 100.0;
    if (rounded.round() - rounded).abs() < 1e-6 {
        format!("{:.0}", rounded)
    } else {
        format!("{:.2}", rounded)
    }
}

fn lead_mode(days: &[u32]) -> i32 {
    match days {
        [0] => 0,
        [1, 0] => 1,
        [3, 0] => 2,
        [7, 3, 0] => 3,
        _ => 4,
    }
}

fn parse_lead_days(mode: i32, custom: &str) -> Result<Vec<u32>> {
    let raw = match mode {
        0 => "0".to_owned(),
        1 => "1,0".to_owned(),
        2 => "3,0".to_owned(),
        3 => "7,3,0".to_owned(),
        4 => custom.to_owned(),
        _ => anyhow::bail!("提前提醒预设无效"),
    };
    let mut values = Vec::new();
    for item in raw.split(',') {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        values.push(item.parse::<u32>().context("提前天数必须是整数")?);
    }
    normalize_lead_days(values)
}

fn account_kind(index: i32) -> Result<PaymentAccountKind> {
    match index {
        0 => Ok(PaymentAccountKind::CreditCard),
        1 => Ok(PaymentAccountKind::Mortgage),
        2 => Ok(PaymentAccountKind::AutoLoan),
        3 => Ok(PaymentAccountKind::CreditLoan),
        4 => Ok(PaymentAccountKind::OnlineLoan),
        _ => anyhow::bail!("还款账户类型无效"),
    }
}

fn model_strings(values: Vec<String>) -> ModelRc<SharedString> {
    ModelRc::from(Rc::new(VecModel::from(
        values
            .into_iter()
            .map(SharedString::from)
            .collect::<Vec<_>>(),
    )))
}

fn unknown_bank(account: &PaymentAccount) -> Option<(String, String)> {
    let id = account.bank_id.as_deref()?;
    if id == "other" || bank_definition(id).is_some() {
        None
    } else {
        Some((
            id.to_owned(),
            format!("未知银行（{}，保留）", account.bank_display_name()),
        ))
    }
}

fn editing_unknown_bank(ui: &MainWindow, accounts: &[PaymentAccount]) -> Option<(String, String)> {
    let id = ui.get_credit_form_id();
    accounts
        .iter()
        .find(|account| account.id == id.as_str())
        .and_then(unknown_bank)
}

fn install_form_models(ui: &MainWindow, unknown: Option<(String, String)>) {
    let mut labels = vec!["未指定银行/机构".to_owned()];
    let mut ids = vec![String::new()];
    labels.extend(
        BANK_REGISTRY
            .iter()
            .map(|bank| bank.display_name.to_owned()),
    );
    ids.extend(BANK_REGISTRY.iter().map(|bank| bank.id.to_owned()));
    if let Some((id, label)) = unknown {
        ids.push(id);
        labels.push(label);
    }
    ui.set_credit_bank_options(model_strings(labels));
    ui.set_credit_bank_ids(model_strings(ids));
    ui.set_credit_due_day_options(model_strings((1..=31).map(|day| day.to_string()).collect()));
}

fn bank_index_for(ui: &MainWindow, account: Option<&PaymentAccount>) -> i32 {
    let Some(account) = account else {
        return 0;
    };
    let Some(id) = account.bank_id.as_deref() else {
        return 0;
    };
    ui.get_credit_bank_ids()
        .iter()
        .position(|candidate| candidate.as_str() == id)
        .unwrap_or(0) as i32
}

fn selected_bank_id(ui: &MainWindow, index: i32) -> Option<String> {
    ui.get_credit_bank_ids()
        .row_data(usize::try_from(index).ok()?)
        .map(|value| value.to_string())
        .filter(|value| !value.is_empty())
}

fn update_form_bank_icon(ui: &MainWindow) {
    let bank_id = selected_bank_id(ui, ui.get_credit_form_bank_index());
    let kind = match ui.get_credit_form_kind_index() {
        1 => PaymentAccountKind::Mortgage,
        2 => PaymentAccountKind::AutoLoan,
        3 => PaymentAccountKind::CreditLoan,
        4 => PaymentAccountKind::OnlineLoan,
        _ => PaymentAccountKind::CreditCard,
    };
    let alias = ui.get_credit_form_alias();
    let effective_bank_id = bank_id
        .as_deref()
        .or_else(|| crate::finance::infer_institution_from_alias(alias.as_str()).map(|b| b.id));
    let custom_name = ui.get_credit_form_bank_name();
    ui.set_credit_form_bank_icon(account_icon(
        effective_bank_id,
        kind,
        Some(custom_name.as_str()),
    ));
    ui.set_credit_form_bank_custom(bank_id.as_deref() == Some("other"));
}

fn update_form_preview(ui: &MainWindow, runtime: &RuntimeHandle) {
    update_form_bank_icon(ui);
    let form_id = ui.get_credit_form_id();
    if form_id.trim().is_empty() && !ui.get_credit_form_alias_manual() {
        let bank_id = selected_bank_id(ui, ui.get_credit_form_bank_index());
        let kind_label = match ui.get_credit_form_kind_index() {
            1 => "房贷",
            2 => "车贷",
            3 => "信用贷",
            4 => "网贷",
            _ => "信用卡",
        };
        let bank_label = if bank_id.as_deref() == Some("other") {
            let name = ui.get_credit_form_bank_name();
            name.trim().to_owned()
        } else {
            bank_id
                .as_deref()
                .filter(|id| *id != "other")
                .and_then(bank_definition)
                .map(|b| b.display_name.to_owned())
                .unwrap_or_default()
        };
        if !bank_label.is_empty() {
            ui.set_credit_form_alias(format!("{bank_label} {kind_label}").into());
        }
    }
    let preview = (|| -> Result<String> {
        let due_day = (ui.get_credit_form_due_day_index() + 1) as u32;
        let final_cycle = ui.get_credit_form_final_cycle();
        let final_cycle = final_cycle.trim();
        let form_is_loan = account_kind(ui.get_credit_form_kind_index())?.is_loan();
        if form_is_loan && !final_cycle.is_empty() {
            parse_cycle(final_cycle).context("结束还款月格式必须是 YYYY-MM")?;
        }
        let form_id = ui.get_credit_form_id();
        let existing = (!form_id.trim().is_empty())
            .then(|| {
                runtime
                    .payment_accounts()
                    .ok()?
                    .into_iter()
                    .find(|account| account.id == form_id.as_str())
            })
            .flatten();
        let is_loan = existing
            .as_ref()
            .map_or(form_is_loan, |account| account.kind.is_loan());
        let today = crate::core::now_china().date_naive();
        // 编辑已存在账户时按已还进度和表单里修改后的规则推算下一待还账期，
        // 不能直接用 first_tracked_cycle，否则首期已还后预览仍显示首期。
        let (next_cycle, amount_cycle) = match existing.as_ref() {
            Some(account) => {
                let mut preview = account.clone();
                preview.due_day = due_day;
                preview.final_cycle = if is_loan {
                    (!final_cycle.is_empty()).then(|| final_cycle.to_owned())
                } else {
                    None
                };
                let settled = runtime.payment_account_settled(&account.id)?;
                (
                    status_for_account(&preview, settled.as_deref(), today).next_cycle,
                    account.amount_cycle.clone(),
                )
            }
            None => (Some(first_tracked_cycle(today, due_day)), None),
        };
        let Some(next_cycle) = next_cycle else {
            return Ok("下一期预览：还款周期已结束".to_owned());
        };
        let due = due_on_for_cycle(&next_cycle, due_day)?;
        let amount = parse_optional_amount(&ui.get_credit_form_amount())?;
        let stale_amount = !is_loan
            && !ui.get_credit_form_amount_touched()
            && existing
                .as_ref()
                .is_some_and(|account| account.amount.is_some())
            && amount_cycle.as_deref() != Some(next_cycle.as_str());
        let amount_part = match amount {
            Some(amt) if !stale_amount => format!("，还款金额 {}", format_cny(amt)),
            _ => String::new(),
        };
        let total_part = if is_loan {
            match parse_optional_amount(&ui.get_credit_form_total_amount()) {
                Ok(Some(tot)) => format!("（借款本金 {}）", format_cny_auto(tot)),
                _ => String::new(),
            }
        } else {
            String::new()
        };
        let stale_amount_part = if stale_amount {
            "；旧金额账期不适用于本期，请按本期账单重新填写金额"
        } else {
            ""
        };
        Ok(format!(
            "下一期预览：{} 账期，实际还款日 {}{}{}{}",
            next_cycle,
            due.format("%Y-%m-%d"),
            amount_part,
            total_part,
            stale_amount_part,
        ))
    })();
    ui.set_credit_form_preview(match preview {
        Ok(value) => value.into(),
        Err(_) => "".into(),
    });
}

/// 表单保存时应绑定到的信用卡账期：按已还进度和当前还款日推算下一待还账期。
fn next_cycle_for_form(
    existing: Option<&PaymentAccount>,
    due_day: u32,
    runtime: &RuntimeHandle,
    today: NaiveDate,
) -> Result<String> {
    let Some(account) = existing else {
        return Ok(first_tracked_cycle(today, due_day));
    };
    let mut preview = account.clone();
    preview.due_day = due_day;
    let settled = runtime.payment_account_settled(&account.id)?;
    Ok(status_for_account(&preview, settled.as_deref(), today)
        .next_cycle
        .unwrap_or_else(|| cycle_key(today)))
}

fn account_from_form(
    ui: &MainWindow,
    runtime: &RuntimeHandle,
    id: &str,
    kind_index: i32,
    alias: &str,
    bank_index: i32,
    custom_bank_name: &str,
    due_day_index: i32,
    remind_time: &str,
    lead_mode_index: i32,
    custom_lead_days: &str,
    final_cycle: &str,
    overdue_enabled: bool,
    enabled: bool,
    amount_str: &str,
    total_amount_str: &str,
) -> Result<PaymentAccount> {
    let now = crate::core::now_china();
    let existing =
        if id.trim().is_empty() {
            None
        } else {
            let found = runtime
                .payment_accounts()?
                .into_iter()
                .find(|account| account.id == id);
            Some(found.ok_or_else(|| {
                anyhow::anyhow!("这个还款账户已不存在，请重新选择或点「新增还款」")
            })?)
        };
    let kind = if let Some(existing) = existing.as_ref() {
        existing.kind
    } else {
        account_kind(kind_index)?
    };
    let bank_id = if bank_index == 0 {
        None
    } else {
        Some(selected_bank_id(ui, bank_index).context("银行选项已变化，请重新选择后再保存")?)
    };
    let bank_name = match bank_id.as_deref() {
        None => None,
        Some("other") => Some(custom_bank_name.trim().to_owned()),
        Some(id) if bank_definition(id).is_some() => {
            bank_definition(id).map(|bank| bank.display_name.to_owned())
        }
        Some(_) => existing
            .as_ref()
            .and_then(|account| account.bank_name.clone()),
    };
    let due_day = (due_day_index + 1) as u32;
    let amount = parse_optional_amount(amount_str)?;
    // 信用卡金额跟随账期：只有用户重新填写金额时才绑定到新的待还账期；
    // 只改别名等其它字段时保留原账期，避免旧账单被误当成新一期。
    let amount_cycle = if kind == PaymentAccountKind::CreditCard && amount.is_some() {
        let unchanged = existing.as_ref().is_some_and(|account| {
            account.amount == amount && !ui.get_credit_form_amount_touched()
        });
        if unchanged {
            existing
                .as_ref()
                .and_then(|account| account.amount_cycle.clone())
        } else {
            Some(next_cycle_for_form(
                existing.as_ref(),
                due_day,
                runtime,
                now.date_naive(),
            )?)
        }
    } else {
        None
    };
    let total_amount = if kind.is_loan() {
        parse_optional_amount(total_amount_str)?
    } else {
        None
    };
    let account = PaymentAccount {
        id: if id.trim().is_empty() {
            uuid::Uuid::new_v4().simple().to_string()
        } else {
            id.to_owned()
        },
        kind,
        alias: alias.trim().to_owned(),
        bank_id,
        bank_name,
        due_day,
        remind_time: parse_time(remind_time)?,
        lead_days: parse_lead_days(lead_mode_index, custom_lead_days)?,
        overdue_enabled,
        enabled,
        first_tracked_cycle: existing
            .as_ref()
            .map(|account| account.first_tracked_cycle.clone())
            .unwrap_or_else(|| first_tracked_cycle(now.date_naive(), due_day)),
        final_cycle: if kind.is_loan() {
            let final_cycle = final_cycle.trim();
            (!final_cycle.is_empty()).then(|| final_cycle.to_owned())
        } else {
            None
        },
        closed_at: existing.as_ref().and_then(|account| account.closed_at),
        rules_changed_at: existing
            .as_ref()
            .map(|account| account.rules_changed_at)
            .unwrap_or(now),
        created_at: existing
            .as_ref()
            .map(|account| account.created_at)
            .unwrap_or(now),
        updated_at: now,
        amount,
        total_amount,
        amount_cycle,
    };
    validate_payment_account(&account)?;
    Ok(account)
}

pub(crate) fn wire_finance_callbacks(ui: &MainWindow, runtime: RuntimeHandle) {
    let ui_save_repo = ui.as_weak();
    let runtime_save_repo = runtime.clone();
    ui.on_save_repo_settings(
        move |enabled, primary_enabled, primary_time, fallback_enabled, fallback_time| {
            let Some(ui) = ui_save_repo.upgrade() else {
                return;
            };
            let result = (|| -> Result<()> {
                let primary = primary_enabled
                    .then(|| parse_time(&primary_time))
                    .transpose()?;
                let fallback = fallback_enabled
                    .then(|| parse_time(&fallback_time))
                    .transpose()?;
                let settings = RepoSettings {
                    enabled: enabled && (primary.is_some() || fallback.is_some()),
                    primary,
                    fallback,
                    rules_changed_at: crate::core::now_china(),
                    updated_at: crate::core::now_china(),
                };
                runtime_save_repo.save_repo_settings(&settings)
            })();
            match result {
                Ok(()) => {
                    ui.set_repo_error("".into());
                    ui.set_repo_form_dirty(false);
                    refresh_finance_ui(&ui, &runtime_save_repo);
                }
                Err(error) => ui.set_repo_error(format!("{error:#}").into()),
            }
        },
    );

    let ui_ack = ui.as_weak();
    let runtime_ack = runtime.clone();
    ui.on_set_repo_acked(move |acked| {
        let Some(ui) = ui_ack.upgrade() else {
            return;
        };
        let result = runtime_ack.set_repo_day_acked(crate::core::now_china().date_naive(), acked);
        match result {
            Ok(()) => {
                ui.set_repo_error("".into());
                refresh_finance_ui(&ui, &runtime_ack);
            }
            Err(error) => ui.set_repo_error(format!("{error:#}").into()),
        }
    });

    let ui_preview = ui.as_weak();
    let runtime_preview = runtime.clone();
    ui.on_preview_credit_form(move || {
        if let Some(ui) = ui_preview.upgrade() {
            update_form_preview(&ui, &runtime_preview);
        }
    });

    let ui_save_account = ui.as_weak();
    let runtime_save_account = runtime.clone();
    ui.on_save_credit_card(
        move |id,
              kind_index,
              alias,
              bank_index,
              custom_bank_name,
              due_day_index,
              remind_time,
              lead_mode_index,
              custom_lead_days,
              final_cycle,
              overdue_enabled,
              enabled,
              amount,
              total_amount| {
            let Some(ui) = ui_save_account.upgrade() else {
                return;
            };
            let result = account_from_form(
                &ui,
                &runtime_save_account,
                &id,
                kind_index,
                &alias,
                bank_index,
                &custom_bank_name,
                due_day_index,
                &remind_time,
                lead_mode_index,
                &custom_lead_days,
                &final_cycle,
                overdue_enabled,
                enabled,
                &amount,
                &total_amount,
            )
            .and_then(|account| runtime_save_account.save_payment_account(&account));
            match result {
                Ok(()) => {
                    ui.set_credit_error("".into());
                    clear_credit_editor(&ui);
                    refresh_finance_ui(&ui, &runtime_save_account);
                }
                Err(error) => {
                    ui.set_credit_error(format!("{error:#}").into());
                    update_form_preview(&ui, &runtime_save_account);
                }
            }
        },
    );

    let ui_delete = ui.as_weak();
    let runtime_delete = runtime.clone();
    ui.on_delete_credit_card(move |id| {
        let Some(ui) = ui_delete.upgrade() else {
            return;
        };
        match runtime_delete.delete_payment_account(&id) {
            Ok(()) => {
                ui.set_credit_error("".into());
                if editor_holds_card(ui.get_credit_form_id().as_str(), id.as_str()) {
                    clear_credit_editor(&ui);
                }
                refresh_finance_ui(&ui, &runtime_delete);
            }
            Err(error) => {
                ui.set_credit_error(format!("{error:#}").into());
                ui.set_status_text(format!("删除还款账户失败：{error:#}").into());
            }
        }
    });

    let ui_edit = ui.as_weak();
    let runtime_edit = runtime.clone();
    ui.on_edit_credit_card(move |id| {
        let Some(ui) = ui_edit.upgrade() else {
            return;
        };
        let Ok(accounts) = runtime_edit.payment_accounts() else {
            ui.set_credit_error("读取还款账户列表失败，请稍后重试".into());
            ui.set_status_text("读取还款账户列表失败，请稍后重试".into());
            return;
        };
        let Some(account) = accounts.iter().find(|account| account.id == id.as_str()) else {
            ui.set_credit_error("这个还款账户已不存在，请刷新后重试".into());
            ui.set_status_text("这个还款账户已不存在，请刷新后重试".into());
            refresh_finance_ui(&ui, &runtime_edit);
            return;
        };
        install_form_models(&ui, unknown_bank(account));
        ui.set_credit_form_id(account.id.clone().into());
        ui.set_credit_form_kind_index(match account.kind {
            PaymentAccountKind::CreditCard => 0,
            PaymentAccountKind::Mortgage => 1,
            PaymentAccountKind::AutoLoan => 2,
            PaymentAccountKind::CreditLoan => 3,
            PaymentAccountKind::OnlineLoan => 4,
        });
        ui.set_credit_form_alias(account.alias.clone().into());
        ui.set_credit_form_alias_manual(true);
        let bank_index = bank_index_for(&ui, Some(account));
        ui.set_credit_form_bank_index(bank_index);
        ui.set_credit_form_bank_name(account.bank_name.clone().unwrap_or_default().into());
        ui.set_credit_form_due_day_index(account.due_day.saturating_sub(1) as i32);
        ui.set_credit_form_remind_time(account.remind_time.format("%H:%M").to_string().into());
        ui.set_credit_form_lead_mode_index(lead_mode(&account.lead_days));
        ui.set_credit_form_lead_days(
            account
                .lead_days
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(",")
                .into(),
        );
        ui.set_credit_form_final_cycle(account.final_cycle.clone().unwrap_or_default().into());
        ui.set_credit_form_amount(
            account
                .amount
                .map(format_amount_for_input)
                .unwrap_or_default()
                .into(),
        );
        ui.set_credit_form_amount_touched(false);
        ui.set_credit_form_total_amount(
            account
                .total_amount
                .map(format_amount_for_input)
                .unwrap_or_default()
                .into(),
        );
        ui.set_credit_form_overdue(account.overdue_enabled);
        ui.set_credit_form_enabled(account.enabled);
        ui.set_credit_form_editing(true);
        ui.set_credit_form_visible(true);
        ui.set_credit_highlight_id(account.id.clone().into());
        ui.set_credit_error("".into());
        update_form_preview(&ui, &runtime_edit);
    });

    let ui_clear = ui.as_weak();
    ui.on_clear_credit_editor(move || {
        if let Some(ui) = ui_clear.upgrade() {
            clear_credit_editor(&ui);
        }
    });

    let ui_paid = ui.as_weak();
    let runtime_paid = runtime.clone();
    ui.on_mark_credit_paid(move |id, cycle| {
        let Some(ui) = ui_paid.upgrade() else {
            return;
        };
        match runtime_paid.mark_payment_account_paid(&id, &cycle) {
            Ok(()) => {
                ui.set_credit_error("".into());
                refresh_finance_ui(&ui, &runtime_paid);
            }
            Err(error) => {
                ui.set_credit_error(format!("{error:#}").into());
                ui.set_status_text(format!("标记本期已还失败：{error:#}").into());
            }
        }
    });

    let ui_undo = ui.as_weak();
    let runtime_undo = runtime.clone();
    ui.on_undo_credit_action(move |id| {
        let Some(ui) = ui_undo.upgrade() else {
            return;
        };
        match runtime_undo.undo_payment_account_action(&id) {
            Ok(()) => {
                ui.set_credit_error("".into());
                refresh_finance_ui(&ui, &runtime_undo);
            }
            Err(error) => {
                ui.set_credit_error(format!("{error:#}").into());
                ui.set_status_text(format!("撤销已还失败：{error:#}").into());
            }
        }
    });

    let ui_close = ui.as_weak();
    let runtime_close = runtime.clone();
    ui.on_close_credit_account(move |id| {
        let Some(ui) = ui_close.upgrade() else {
            return;
        };
        match runtime_close.close_payment_account(&id) {
            Ok(()) => {
                ui.set_credit_error("".into());
                refresh_finance_ui(&ui, &runtime_close);
            }
            Err(error) => {
                ui.set_credit_error(format!("{error:#}").into());
                ui.set_status_text(format!("标记已结清失败：{error:#}").into());
            }
        }
    });

    let ui_resume = ui.as_weak();
    let runtime_resume = runtime;
    ui.on_resume_credit_account(move |id| {
        let Some(ui) = ui_resume.upgrade() else {
            return;
        };
        match runtime_resume.resume_payment_account(&id) {
            Ok(()) => {
                ui.set_credit_error("".into());
                refresh_finance_ui(&ui, &runtime_resume);
            }
            Err(error) => {
                ui.set_credit_error(format!("{error:#}").into());
                ui.set_status_text(format!("恢复还款账户失败：{error:#}").into());
            }
        }
    });
}

/// 理财 Toast 的点击目标分类。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FinanceToastTarget {
    ReverseRepo,
    PaymentAccount { account_id: Option<String> },
}

pub(crate) fn finance_toast_target(event_id: &str) -> Option<FinanceToastTarget> {
    if event_id == "finance:repo" {
        return Some(FinanceToastTarget::ReverseRepo);
    }
    if let Some(id) = event_id.strip_prefix("finance:payment:") {
        return Some(FinanceToastTarget::PaymentAccount {
            account_id: (!id.is_empty()).then(|| id.to_owned()),
        });
    }
    if event_id == "finance:payment" || event_id == "finance:card" {
        return Some(FinanceToastTarget::PaymentAccount { account_id: None });
    }
    if let Some(id) = event_id.strip_prefix("finance:card:") {
        return Some(FinanceToastTarget::PaymentAccount {
            account_id: (!id.is_empty()).then(|| id.to_owned()),
        });
    }
    None
}

/// 逆回购「今日已处理」实际写入的日期。
pub(crate) fn repo_ack_date(event_date: &str, today: NaiveDate) -> Result<NaiveDate> {
    let date = NaiveDate::parse_from_str(event_date.trim(), "%Y-%m-%d")
        .map_err(|_| anyhow::anyhow!("提醒日期无法识别，未修改已处理状态"))?;
    if date > today {
        anyhow::bail!("提醒日期在未来，未修改已处理状态");
    }
    Ok(date)
}

/// 表单里正在编辑的是否就是这个账户。
pub(crate) fn editor_holds_card(form_id: &str, account_id: &str) -> bool {
    !form_id.trim().is_empty() && form_id == account_id
}

pub(crate) fn clear_credit_editor(ui: &MainWindow) {
    install_form_models(ui, None);
    ui.set_credit_form_id("".into());
    ui.set_credit_form_kind_index(0);
    ui.set_credit_form_alias("".into());
    ui.set_credit_form_alias_manual(false);
    ui.set_credit_form_bank_index(0);
    ui.set_credit_form_bank_icon(bank_icon(None));
    ui.set_credit_form_bank_custom(false);
    ui.set_credit_form_bank_name("".into());
    ui.set_credit_form_due_day_index(4);
    ui.set_credit_form_remind_time("09:00".into());
    ui.set_credit_form_lead_mode_index(2);
    ui.set_credit_form_lead_days("3,0".into());
    ui.set_credit_form_final_cycle("".into());
    ui.set_credit_form_amount("".into());
    ui.set_credit_form_amount_touched(false);
    ui.set_credit_form_total_amount("".into());
    ui.set_credit_form_overdue(true);
    ui.set_credit_form_enabled(true);
    ui.set_credit_form_editing(false);
    ui.set_credit_form_visible(false);
    ui.set_credit_form_preview("".into());
    ui.set_credit_error("".into());
}
