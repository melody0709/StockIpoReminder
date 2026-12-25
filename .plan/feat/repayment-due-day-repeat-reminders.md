# 还款日当天多时段追催提醒设计方案

- **状态**：已实现；`rtk cargo fmt`、`rtk cargo test`（277 passed / 1 ignored）与 0.6.8 发布打包、布局校验已通过（2026-12-25）
- **目标版本**：`0.6.8`（基于当前 `0.6.7`）
- **已确认参数**：追催间隔 **每 3 小时**（至 `22:00`）；逾期期间（开启「逾期后每天提醒」）采用 **O1：同步每 3 小时追催至 `22:00`**。
- **核心目标**：解决还款日当天只提醒 1 次、点击「稍后处理」后当天不再补弹导致漏还的问题，在不增加数据库迁移和表单复杂度的前提下，实现「提前日轻提醒、到期日与逾期日自动每 3 小时追催、点本期已还即停」。

---

## 1. 背景与现状根因

当前还款提醒（信用卡、房贷、车贷、信用贷、网贷，统一由 `PaymentAccount` 驱动）存在以下调度特征：

1. **单日单槽位**：`src/finance/credit_card.rs` 中 `due_reminders()` 对每个 `lead_days` 档位只按 `account.remind_time` 生成 **1 条**提醒（`valid_until = end_of_day(remind_date)`），去重键 `occurrence_key` 不含时分，还款日当天（`lead == 0`）全天最多只触发 1 次。
2. **展示即永久落库去重**：`src/ui/runtime_bridge.rs` 中 `show_finance_batch()` 在提醒窗口可见 150ms 后即调用 `runtime.finance_presented()`，将该 `occurrence_key` 写入 SQLite `finance_shown` 与内存 `shown_this_session`。
3. **「稍后处理」仅隐藏窗口**：`ui/main.slint` 的 `root.dismiss()` → `src/ui/callbacks.rs` 的 `on_dismiss` 仅调用 `reminder.hide()`，不回退 `finance_shown` 也不安排延后重弹。因此只要错过首次弹窗或点了「稍后处理」，当天（即使重启程序）再无第二次提醒。
4. **逾期现状**：自 `0.6.6` 起，开启 `overdue_enabled` 的账户会在逾期期间每天到 `remind_time` 提醒一次（「已逾期 N 天」），但同一天同样只有 1 次机会。

---

## 2. 需求范围与非目标

### 2.1 本期范围（In Scope）

- **提前提醒日（`lead > 0`，如提前 3 天）**：保持原有逻辑，每天仅在 `remind_time` 提醒 **1 次**，避免提前刷屏。
- **还款日当天（`lead == 0`）**：采用**方案 A（固定间隔循环）**——在未标记「本期已还」前，从账户设定的 `remind_time` 开始，每隔固定间隔（默认 **2 小时**）自动补弹一次，最晚到 **`22:00`**（对齐现有 `validate_payment_account` 允许的 `08:00–22:00` 提醒区间）。
  - 例：`remind_time = 09:00` → 当天槽位为 `09:00, 11:00, 13:00, 15:00, 17:00, 19:00, 21:00`（7 槽）。
  - 例：`remind_time = 08:00` → `08:00, 10:00, 12:00, 14:00, 16:00, 18:00, 20:00, 22:00`（8 槽）。
  - 例：`remind_time = 20:30` → `20:30`（加 2 小时为 `22:30 > 22:00`，仅 1 槽）。
- **立即终止条件**：用户在弹窗或还款页点击「本期已还」（或暂停账户、标记已结清）后，当天剩余所有追催槽位立即失效，不再弹出也不再为它们唤醒后台线程。
- **逾期期间（`due < today` 且 `overdue_enabled == true`）**：
  - **推荐默认策略（O1）**：复用同一套 `daily_repeat_slots()`，逾期当天同样从 `remind_time` 起每 2 小时追催至 `22:00`，直到点「本期已还」（逾期风险高于到期当天，逻辑一致且 100% 复用代码）。
  - **可选保守策略（O2）**：仅还款日当天多时段追催，逾期期间保持每天 1 次（评审时可拍板切换，仅一行调用差异）。

### 2.2 非目标（Non-Goals / 留作二期）

- 本期不做 SQLite schema 变更（零表结构迁移，保持 schema v17）。
- 本期不在还款账户表单中新增「追催间隔 / 截止时间」独立输入框，保持表单紧凑；后续若确有按账户自定义需求再扩展。
- 本期不改造「稍后处理」为持久化自定义 Snooze（如「30 分钟后提醒」），因已有每 2 小时自动追催兜底；若后续需要短时 Snooze，可在现有框架上独立增量演进。

---

## 3. 核心算法与架构设计

### 3.1 统一槽位生成函数（单一事实来源）

在 `src/finance/credit_card.rs` 定义常量与纯函数，`due_reminders()` 与 `next_future()` **共用同一函数**，杜绝调度与唤醒脱节：

```rust
const DUE_DAY_REPEAT_INTERVAL_MINUTES: i64 = 120; // 每 2 小时
const DUE_DAY_REPEAT_CUTOFF: NaiveTime = time(22, 0);

/// 生成同一天从 `remind_time` 起至 `22:00`（含）的重复提醒时间槽；至少包含首槽 `remind_time`。
fn daily_repeat_slots(remind_time: NaiveTime) -> Vec<NaiveTime> {
    let mut slots = vec![remind_time];
    let mut current = remind_time;
    while let Some(next) = current.overflowing_add_signed(chrono::Duration::minutes(
        DUE_DAY_REPEAT_INTERVAL_MINUTES,
    )) {
        // Note: NaiveTime::overflowing_add_signed 返回 (NaiveTime, i64) 其中第二项为跨天秒数
        ...
    }
    slots
}
```

实际实现使用 `let (next, overflow) = current.overflowing_add_signed(step);`：
- 若 `overflow != 0 || next > DUE_DAY_REPEAT_CUTOFF`，终止循环；
- 否则 `slots.push(next); current = next;`。

这样保证：
- 严格递增、永不跨午夜死循环；
- `remind_time <= 22:00` 已被 `validate_payment_account` 校验，即使历史数据异常超过 `22:00` 也会安全返回 `[remind_time]` 单槽。

### 3.2 半开有效窗口：彻底防止「晚开机多槽堆叠轰炸」

这是多时段追催最关键的边界设计：

- **问题场景**：账户设 `09:00`，用户当天 `15:30` 才开机。此时 `09:00, 11:00, 13:00, 15:00` 均已 `<= now`。若所有槽位有效期都写 `end_of_day`，则会一次性弹出 4 条同一账户的重复提醒。
- **解法**：为每个槽位 `slots[i]` 赋予精确的有效窗口 `[slot_at(i), valid_until(i))`：
  - 若存在下一槽位 `slots[i + 1]`：`valid_until = at(date, slots[i + 1])`（半开区间 `slot_at <= now && now < valid_until`）。
  - 若为当天最后一个槽位：`valid_until = end_of_day(date)`（即 `[last_slot, 23:59:59)`）。
- **收益**：
  1. **任意时刻同一账户至多命中 1 个槽位**（永远是当前最新槽位）：`15:30` 开机只弹 `15:00` 那 1 条，不会补弹早上的 3 条。
  2. **自动对齐 `pending_finance` 过期清理**：`src/ui/runtime_bridge.rs` 中消费 `pending_finance` 时已内置 `front.reminders.iter().all(|item| item.valid_until <= now)` 过滤逻辑；若旧窗口长时间未关导致多个追催入队，过期槽位会被自动丢弃，不会连续弹出陈旧追催。
  3. **自动对齐 `FinanceRuntimeState::failed` 重试边界**：展示失败后 30 秒重试上限是 `.min(reminder.valid_until)`，跨越槽位边界时旧槽位自然退出，新槽位无缝接管。
  4. **晚间兜底不丢**：若 `22:30` 才开机，最后一个槽位（如 `21:00`）窗口持续到 `23:59:59`，仍会补弹 1 次提醒当天未还。

### 3.3 `occurrence_key` 命名与零迁移向后兼容

- **提前提醒日（`lead > 0`）**：保持原样，无变化。
  - 信用卡：`<id>:<cycle>:<lead>:<due>`
  - 贷款：`<kind>:<id>:<cycle>:<lead>:<due>`
- **还款日当天（`lead == 0`）**：
  - **首槽（`index == 0`，即 `slot == remind_time`）**：**保持原键格式完全不变**（`<id>:<cycle>:0:<due>` / `<kind>:<id>:<cycle>:0:<due>`）。
    - 好处：所有既有单测兼容；用户升级当天若首槽已展示过，不会在同一窗口内重复弹出首槽。
  - **追催槽位（`index > 0`）**：在原键后追加 `:<HHMM>`，例如：
    - 信用卡：`card:2026-10:0:2026-10-05:1100`
    - 房贷：`mortgage:loan:2026-10:0:2026-10-05:1300`
- **逾期期间（若采用 O1 同步追催）**：
  - **首槽（`index == 0`）**：保持 `0.6.6` 原键 `…:overdue:<due>:<today>` 不变。
  - **追催槽位（`index > 0`）**：追加 `:<HHMM>`，即 `…:overdue:<due>:<today>:1100`。
- **数据库兼容**：`finance_shown` 表主键为 `(kind, source_id, occurrence_key)`，直接复用，无需 schema 迁移，且 `cleanup_finance_shown` 按 `event_date` 清理不受任何影响。

### 3.4 `due_reminders()` 与 `next_future()` 同步改造

1. **`due_reminders()`**：
   - 在 `lead_days` 循环中：
     - 当 `*lead == 0` 时，槽位序列为 `daily_repeat_slots(account.remind_time)`；
     - 当 `*lead > 0` 时，槽位序列为 `vec![account.remind_time]`。
   - 抽取共用辅助函数 `due_slot_in_day(date, &slots, rules_changed_at, now) -> Option<(usize, NaiveTime, ChinaDateTime)>`：
     - 遍历 `(index, slot)`，计算 `due_at = at(date, slot)` 与 `valid_until`（下一槽位时间或 `end_of_day(date)`）；
     - 过滤 `due_at >= rules_changed_at && due_at <= now && now < valid_until`；
     - 返回唯一命中的槽位并构造 `FinanceReminder`，再经 `!is_shown(&item.occurrence_key)` 判断是否输出。
   - 逾期分支（若采用 O1）直接复用 `daily_repeat_slots` + `due_slot_in_day`。

2. **`next_future()`**：
   - 同样对 `*lead == 0` 遍历 `daily_repeat_slots(account.remind_time)`（对 `*lead > 0` 仅遍历 `[account.remind_time]`），取所有满足 `at_candidate >= account.rules_changed_at && at_candidate > now` 的最早时间点。
   - 逾期分支 `next_overdue_slot()` 同步改为遍历今天（从 `due + 1` 与 `today` 的较大值开始）及明天的 `daily_repeat_slots(account.remind_time)`，返回 `> now && >= rules_changed_at` 的最早时间点。
   - **验证闭环**：`09:00` 展示后，`run_loop` 计算 `next_finance_wake` 会精准排到 `11:00`；点「本期已还」后 `mark_payment_account_paid` 触发 `self.wake()`，`settled` 已覆盖本期，下一次唤醒立即跳到下月账期。

3. **`rules_changed_at` 交互**：
   - 规则修改（改还款日/改提醒时间/恢复账户）刷新 `rules_changed_at`：只跳过 `< rules_changed_at` 的历史槽位，当天晚于 `rules_changed_at` 的后续槽位照常生效。
   - 修改金额/借款本金不刷新 `rules_changed_at`（沿用 0.6.5 逻辑），不影响当天追催。

### 3.5 弹窗文案、UI 说明与交互细节

1. **提醒弹窗文案（`src/finance/credit_card.rs`）**：
   - **还款日首槽（`index == 0`）**：
     - 标题：`{label}还款提醒 · 今天到期`
   - **还款日追催槽位（`index > 0`）**：
     - 标题：`{label}还款提醒 · 今天到期（尚未标记已还）`
   - **逾期追催槽位（若采用 O1 且 `index > 0`）**：
     - 标题：`{label}还款提醒 · 已逾期 {overdue_days} 天（尚未标记已还）`
   - **正文增强**：
     - 若该账户填写了当期有效金额（`account.amount` 且 `account.amount_matches_cycle(cycle)`），在正文中补充一行 `本期应还：{format_cny(amount)}`；
     - 在追催槽位正文中补充一句 `未标记「本期已还」前，今天每 2 小时提醒一次（至 22:00）。` 让用户明确预期，不再担心点了「稍后处理」会石沉大海。

2. **窗口长驻未关时的队列交互（边界确认）**：
   - 若 `09:00` 弹窗一直开着未关，到 `11:00` 时 `run_loop` 发出新事件，`runtime_bridge` 见 `window_visible == true` 会调用 `queue_finance_batch`（播放提示音 + 发系统 Toast + 入队 `pending_finance`）。
   - 若用户在旧弹窗点「本期已还」：`mark_payment_account_paid` 落库后，队列消费调用 `finance_reminder_is_current()` 返回 `false`，`11:00` 排队项会被自动丢弃，不会误弹。
   - 若用户长时间离开电脑（`09:00` 一直开着到 `15:30`）：`11:00` 与 `13:00` 因 `valid_until <= now` 自动过期丢弃，不会连弹多条。
   - 若用户在 `11:05` 对 `09:00` 弹窗点「稍后处理」：队列中 `11:00` 仍有效，会顺滑切到 `11:00` 提醒（提示已到下一个 2 小时节点）。

3. **界面与文档一致性**：
   - `src/ui/finance.rs`：列表卡片副文案或提示说明补充当天追催语义（保持 800px 窄窗口下不截断，沿用紧凑单行/双行布局校验）。
   - `README.md`、`CHANGELOG.md`（`[未发布]` 小节）、`RELEASE_NOTES.md` 同步更新还款日当天追催规则说明。

---

## 4. 预计改动文件清单

| 文件 | 改动说明 |
| --- | --- |
| `src/finance/credit_card.rs` | 新增 `daily_repeat_slots()` 与 `due_slot_in_day()`；改造 `due_reminders()`、`next_future()`、`next_overdue_slot()`、`reminder()`、`overdue_reminder()`；补充完整单元测试 |
| `src/finance/schedule.rs` | 补充数据库级集成测试：验证还款日当天多时段展示、晚开机不堆叠、点击「本期已还」后当天后续槽位立即停止、`next_finance_wake` 精准推进 |
| `src/ui/finance.rs` | 视需要微调提示文案（如保持 `overdue_reminder_note` 与卡片简洁度一致） |
| `README.md` / `CHANGELOG.md` / `RELEASE_NOTES.md` | 同步文档与变更记录 |

> 改动高度集中在 `src/finance/credit_card.rs`，不触碰 SQLite schema、不改 `runtime/run_loop.rs` 核心循环、不改 `ui/main.slint` 窗口结构，回归风险极低。

---

## 5. 验证与测试矩阵

### 5.1 单元测试（`src/finance/credit_card.rs`）

1. **槽位生成边界**：
   - `09:00` → `[09:00, 11:00, 13:00, 15:00, 17:00, 19:00, 21:00]`
   - `08:00` → 含 `22:00` 端点，共 8 槽
   - `20:00` → `[20:00, 22:00]`
   - `20:30` / `22:00` → 仅 1 槽，不越过 `22:00`、不跨午夜
2. **提前日不追催**：`lead = 3` 在 `11:00 / 15:00` 不再生成第二条提醒。
3. **还款日半开窗口与防堆叠**：
   - `09:00` 展示后，`10:59` 无提醒，`11:00` 生成追催槽位（键为 `…:1100`）；
   - `15:30` 首次开机（此前均未展示），只返回 `15:00` 这 1 条，不补弹 `09:00 / 11:00 / 13:00`；
   - `22:30` 开机（此前均未展示），仍返回末槽 `21:00` 兜底 1 条。
4. **首槽键向后兼容**：首槽 `occurrence_key` 与旧版完全一致；已展示首槽升级后不重复弹首槽，但 `11:00` 正常追催。
5. **`rules_changed_at` 边界**：`10:00` 修改规则跳过 `09:00` 首槽，`11:00` 起正常触发；`21:30` 修改规则当天不再补发。
6. **`next_future()` 唤醒推进**：`09:05` → `11:00`；`21:05` → 次日（若开启逾期）或下月账期（若关闭逾期）。
7. **标记已还 / 暂停 / 结清立即终止**：`settled` 覆盖当期后，`11:00` 无提醒且 `next_future` 跳至下期。
8. **逾期多时段追催（若采用 O1）**：验证逾期第 N 天同样每 2 小时追催、晚开机不堆叠、标记已还后立即停止。

### 5.2 端到端与工程验证

- `rtk cargo fmt`
- `rtk cargo test`（全部既有测试 + 新增测试通过）
- `rtk cmd /c build.bat --package`（按仓库发布规范生成 EXE / MSI / 便携包 / 校验和）
- `rtk pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/validate-build-layout.ps1`

---

## 6. 评审待确认点

实施前仅需确认以下两项偏好：

1. **追催间隔**：默认 **每 2 小时**（`09:00 → 11:00 → 13:00 → 15:00 → 17:00 → 19:00 → 21:00`），还是希望改成 **每 3 小时**（`09:00 → 12:00 → 15:00 → 18:00 → 21:00`）？
2. **逾期期间策略**：开启「逾期后每天提醒」的账户，逾期期间是 **O1：同步每 2 小时追催至 22:00（推荐）**，还是 **O2：保持每天 1 次**？
