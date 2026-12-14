# 沪深可转债网上申购提醒 — 调研与实现方案

- 日期：2026-12-10
- 版本基线：0.6.6，schema v16（[mod.rs](file:///d:/GITHUB_melody0709/stock_new/src/storage/mod.rs#L39)）
- 范围：**仅沪深可转债网上申购**（不含可交换债、不含北交所债券）
- 结论：数据源已实测可用，但**不存在"提前很久的预告"**——最早只能从发行公告日（约 T-2 ~ T-4）拿到申购日程。因此债券不适合进"未来 60 天"列表，只能做"近期待申购 + 申购日当天提醒"。

## 1. 现状：程序完全没有债券申购能力

| 采集器 | 实际取数 | 证据 |
|---|---|---|
| 东方财富 | `RPTA_APP_IPOAPPLY`，实测只有股票（未来窗口仅返回股票行） | [eastmoney.rs](file:///d:/GITHUB_melody0709/stock_new/src/network/eastmoney.rs#L3-L22) |
| 上交所 | 新股发行页 `COMMON_SSE_IPO_IPO_LIST_L` | [sse.rs](file:///d:/GITHUB_melody0709/stock_new/src/network/sse.rs#L3-L13) |
| 巨潮 | `neweipo/index/ipoListQuery`（新股） | [cninfo.rs](file:///d:/GITHUB_melody0709/stock_new/src/network/cninfo.rs#L3-L16) |
| 北交所 | 新股发行列表 | [bse.rs](file:///d:/GITHUB_melody0709/stock_new/src/network/bse.rs#L22-L41) |

- 模型层无债券概念：[model.rs](file:///d:/GITHUB_melody0709/stock_new/src/model.rs#L50-L61) 的 `Exchange` / `Board` / `FundingMode` 只有股票语义（市值申购 / 全额缴付）。
- 全仓库唯一"债券"文案是逆回购说明：[main.slint](file:///d:/GITHUB_melody0709/stock_new/ui/main.slint#L952)。

## 2. 打新债与打新股的规则差异（决定时段、资金语义与文案）

| 项 | 新股（现状） | 可转债 |
|---|---|---|
| 门槛 | 沪深需市值 | 信用申购，**无需市值** |
| 申购时段 | 沪 9:30 / 深 9:15 起 | 沪 9:30-11:30、13:00-15:00；深 **9:15**-11:30、13:00-15:00 |
| 申购时资金 | 北交所需全额缴付 | **申购不缴款** |
| 额度 | 市值/上限 | 最小 1 手（10 张，1000 元）；上限通常 1000 手（100 万元），实测沪深一致 |
| 关键后续日 | 中签结果日、缴款日 | T+1 中签率；**T+2 中签结果 + 当日日终前足额缴款** |
| 违约代价 | — | 连续 12 个月内累计 3 次中签未足额缴款 → 6 个月内不得参与新股/可转债/可交换债申购 |
| 概率 | — | 网上中签率极低（实测样本 0.0009%–0.005%） |
| 上市 | — | 申购后约 2–4 周（样本：11-23 申购 → 12-14 上市） |

依据：上交所《上市公司可转换公司债券发行实施细则》第八条、上交所《上市公司证券发行与承销业务实施细则（2025 年修订）》、证监会《证券发行与承销管理办法》第十三条，以及 2026 年多份发行公告原文（见文末来源）。

含义：

- 现有 `default_sessions` 的沪深起点（沪 9:30、深 9:15）**恰好与债券一致**，[core.rs](file:///d:/GITHUB_melody0709/stock_new/src/core.rs#L93-L139) 可直接复用；`safety_cutoff`（默认 14:55，min 15:00）语义不变。
- 资金语义必须新增：既不是 `MarketValue` 也不是 `FullCash`，否则会套用"市值申购 / 全额缴付"错误文案。
- T+2 缴款是**最该提醒**的节点（弃购有 6 个月禁打新惩罚），且金额取决于中签数量（每中 1 手 1000 元），程序不读账户，只能提示"确保足额资金"。

## 3. 数据源实测（2026-12-10 真实探测）

| 来源 | 接口 | 可用字段 | 提前量 / 结论 |
|---|---|---|---|
| 巨潮（与现有 cninfo 采集同域） | `GET https://www.cninfo.com.cn/new/bond/queryBondList` | 312 条：`bondCode` `bondName` `secCode` `secName` `market` `subscribeDate` `winningDate` `ipoDate` `issuanceScale` `winningRate` `conversionPrice` `bondPrice` `conversionDate` `limitDate` `plate` | 无需 token；记录含发行公告日（样本 T-4）。**待验证：申购日前是否已入列表** |
| 巨潮按日事件 | `GET .../new/bond/queryEvent?queryDate=YYYY-MM-DD` | 分桶 `release` / `registration` / `roadshow` / `subscribe` / `winningRate` / `ipo`，每条含完整日程 | 实测 11-19（公告日）已能查到 11-23 申购的债券 → **可按未来日期扫描发现待申购** |
| 东财可转债一览 | `reportName=RPT_BOND_CB_LIST` | `SECURITY_CODE` `SECURITY_NAME_ABBR` `CORRECODE`（申购代码）`CORRECODE_NAME_ABBR` `PUBLIC_START_DATE` `PUBLIC_START_DATE_HOURS`（截止 15:00）`LISTING_DATE` `ACTUAL_ISSUE_SCALE` `ONLINE_GENERAL_AAU`（上限，手）`ONLINE_GENERAL_LWR`（中签率）`RATING` `CONVERT_STOCK_CODE` `SECURITY_SHORT_NAME` | 实测 `PUBLIC_START_DATE >= 今天` 为 0 条 → **只有已申购的**；缺中签结果日 / 缴款日 |
| 东财日历 | `securities/api/data/v1/get` + `RPT_IPO_CALENDAR`，`SECURITY_TYPE=1` 为债 | 申购 / 中签率 / 中签号 / **缴款日** / 上市 五类日期 | 可补缴款日；实测未来窗口无债券申购行 |
| 巨潮 webapi 专题 | `webapi.cninfo.com.cn/api/sysapi/p_sysapi1123` | 字段最全（申购代码、上限、单位、中签结果公告日、债权登记日、优先配售日） | 实测无 token 返回 `451 未经授权`（需 cninfo.js 生成 `Accept-Enckey`）→ **排除** |
| 现有 `RPTA_APP_IPOAPPLY` | — | 只有股票 | 不含债券，不能复用 |

代码前缀（实测）：沪市转债 `110/113/118`，申购代码 `7xxxxx`；深市主板 `127/128` → 申购代码 `07xxxx`；深市创业板 `123` → 申购代码 `37xxxx`。

**关键限制**：所有可用来源都只在发行公告后（最早 T-2 ~ T-4）才有数据；实测 2026-12-11 ~ 2027-01-31 东财日历无债券申购行，因此"申购前可见性"必须在实现期用真实待申购样本验证（见 §6）。

## 4. 设计方案

### 4.1 事件模型（复用现有事件与提醒管线）

- 复用 `ipo_events` 表与提醒管线，新增品种判别列 `security_kind`（1=股票，2=可转债）→ schema v17 迁移（模式见 [schema.rs](file:///d:/GITHUB_melody0709/stock_new/src/storage/schema.rs#L4-L26)）。
- 身份：`id = exchange:bond_code`；`security_code` 存转债代码，`apply_code` 存申购代码（`display_code()` 已优先显示 `apply_code`，见 [model.rs](file:///d:/GITHUB_melody0709/stock_new/src/model.rs#L129-L131)）。
- 唯一性：现有唯一索引 `ux_ipo_events_exchange_security(exchange, security_code)`（[schema.rs](file:///d:/GITHUB_melody0709/stock_new/src/storage/schema.rs#L410)）对债券仍成立——转债代码（110/113/118、123/127/128）与股票代码（600/601/603/605/688、000/001/002/003/300/301）不重叠。
- `FundingMode` 新增变体（如 `CreditSubscription = 2`）：申购不缴款、无市值门槛；`required_market_value` / `required_cash` 留空。
- 债券专属展示字段（发行规模、转股价、评级、正股代码/简称、申购上限）建议存 `bond_meta_json`（与 `sessions_json` 同风格的单列），避免为展示字段大改表结构；是否落列可在切片 A 评审时定。

### 4.2 识别与时段

- 新增债券专用识别（不要走 [core.rs](file:///d:/GITHUB_melody0709/stock_new/src/core.rs#L60-L91) 的股票前缀推断——`110/113/118` 会被误判为深市），按"转债代码前缀 + 申购代码前缀"双判据确定 `Exchange` / `Board`（沪主板/科创、深主板/创业）。
- 时段复用 `default_sessions`，`effective_cutoff` 语义不变（[core.rs](file:///d:/GITHUB_melody0709/stock_new/src/core.rs#L141-L156)）。

### 4.3 数据源接入

- 新增 `collect_cninfo_bond`：`queryBondList` 全量 + 未来 N 天（建议 14 天）`queryEvent` 扫描，用于发现待申购债券。
- 新增 `collect_eastmoney_bond`：`RPT_BOND_CB_LIST`（代码/申购代码/上限/中签率/评级/正股/上市日）+ `RPT_IPO_CALENDAR`（`SECURITY_TYPE=1`，补中签结果日与缴款日）。
- 注册点：[synchronization.rs](file:///d:/GITHUB_melody0709/stock_new/src/runtime/synchronization.rs#L96-L104) 的 `collectors` 数组（4 → 6），候选过滤与合并走 [synchronization.rs](file:///d:/GITHUB_melody0709/stock_new/src/runtime/synchronization.rs#L208-L245) 与 `reconcile_candidates`（[core.rs](file:///d:/GITHUB_melody0709/stock_new/src/core.rs#L327-L428)）。
- 覆盖结论：债券来源**单独统计**，不得污染"今日无新股"结论（`missing_required_sources` / `sync_conclusion`，[synchronization.rs](file:///d:/GITHUB_melody0709/stock_new/src/runtime/synchronization.rs#L186-L189)）；新增"今日无新债 / 新债来源覆盖不完整"文案。
- 来源级退避、契约检查、计数审计沿用现有 `CollectorOutput` / `collector_audit` 机制。

### 4.4 提醒

- 申购日：复用 `plan_reminders`（[core.rs](file:///d:/GITHUB_melody0709/stock_new/src/core.rs#L158-L287)）的时段与升级节奏；文案改为"信用申购，无需市值，申购不缴款"，并提示常见顶格上限 1000 手（不替用户下单、不记录申购数量）。
- T+2：中签结果查询 + 缴款提醒（重点），文案"确保账户有足额可用资金，每中 1 手需 1000 元；未足额缴款计入弃购"。
- 上市日：复用上市提醒开关，文案保持中性（可转债存在破发与违约风险，程序不判断收益）。
- "确认已申购"二次确认、过期不补弹、可操作时段限制等现有语义全部复用。

### 4.5 公告元数据

- [search.rs](file:///d:/GITHUB_melody0709/stock_new/src/announcement/search.rs#L11-L27) 按 `Exchange` 分派；债券需要新增"发行公告 / 发行提示性公告 / 上市公告"检索与域名白名单校验，仍**只保存标题、发布时间与官方链接，不解析 PDF**。

### 4.6 界面与设置

- 列表与卡片标注"新债"，展示发行规模、转股价、评级、正股、申购上限（手）与缴款日；详情列表现有表头（[main.slint](file:///d:/GITHUB_melody0709/stock_new/ui/main.slint#L1883)、[main.slint](file:///d:/GITHUB_melody0709/stock_new/ui/main.slint#L1905)）需扩展；导航与筛选（[main.slint](file:///d:/GITHUB_melody0709/stock_new/ui/main.slint#L651-L693)）增加品种维度。
- 设置新增"可转债申购提醒"开关（与"中签与缴款提醒"开关并列，见 [main.slint](file:///d:/GITHUB_melody0709/stock_new/ui/main.slint#L1393)）；沿用现有沪/深市场开关。

### 4.7 存储与迁移

- `LATEST_SCHEMA_VERSION` 16 → 17，新增 `migrate_v17`（新增 `security_kind` 列 + 回填存量=1），备份与完整性检查策略沿用现有流程。

## 5. 分阶段实施（垂直切片，逐片可验证）

1. **切片 A：采集与落库** — 新增两个债券采集器 + `security_kind` 迁移 + 单测；只在列表展示，无提醒。
2. **切片 B：申购日提醒** — 债券时段/资金语义/文案 + 确认已申购；复用现有提醒管线。
3. **切片 C：后续提醒与公告** — 中签结果日、缴款日、上市日提醒 + 债券公告元数据检索。
4. **切片 D：界面与文档** — 筛选/详情/设置项 + README、CHANGELOG `[未发布]`、RELEASE_NOTES 同步。

## 6. 验证

- 单元测试：新增固定 fixture（`tests/fixtures/collectors/` 下按现有命名新增债券样本），不引入随机网络访问；覆盖解析、身份、时段、缴款日合并与来源审计。
- 联网验收：必须使用独立 `--data-root`，不得污染正式数据。
- **必做实测**：出现"已公告未申购"的债券时，验证巨潮 `queryBondList` 是否在申购日前返回该债券；若不返回，则以未来 14 天 `queryEvent` 扫描作为唯一发现路径，并在健康页明确来源覆盖。
- 回归：`rtk cargo fmt`、`rtk cargo test`、`rtk cmd /c build.bat --package`、`scripts/validate-build-layout.ps1`。

## 7. 风险与明确不做

- **提前量短**（T-2 ~ T-4）："未来 60 天"对债券基本无效，界面文案需说明"债券仅在发行公告后可见"。
- **破发与违约风险**：提醒文案不得暗示稳赚，与现有"不判断收益"原则一致。
- 不纳入：可交换债、北交所债券、读取账户/市值/中签结果、自动申购或下单、解析公告 PDF。
- 不采用：巨潮 webapi token 方案（`451`，且依赖 JS 生成密钥）。
- 接口改版/限流风险：沿用来源级退避、缓存、契约检查与人工核验降级。

## 8. 待确认

1. 债券任务进入"今日任务 / 未来 60 天"同一列表（加品种筛选），还是独立页签？
2. 是否需要在详情里展示"顶格申购上限"与"每中 1 手 1000 元"的固定提示（纯文案，不记录用户申购数量）？

## 来源

- [上交所《上市公司可转换公司债券发行实施细则》](http://www.sse.com.cn/lawandrules/sselawsrules2025/stocks/issue/c/c_20250515_10778988.shtml)
- [上交所《上市公司证券发行与承销业务实施细则（2025 年修订）》](http://www.sse.com.cn/lawandrules/sselawsrules2025/bond/convertible/issue/c/c_20250609_10781287.shtml)
- [证监会《证券发行与承销管理办法》第十三条](https://www.csrc.gov.cn/csrc/c106256/c1654028/content.shtml)
- [曙光信息可转债发行公告（上限 1000 手、申购不缴款）](http://paper.cnstock.com/html/2026-07/13/content_2243181.htm)
- [申能股份可转债发行提示性公告（T+1 中签率、T+2 日终缴款）](http://www.sse.com.cn/disclosure/listedinfo/announcement/c/new/2026-07-24/600642_20260724_OU5G.pdf)
- [深市可转债申购时间 9:15-11:30（申菱环境发行提示性公告）](http://www.cnfin.com/announ/detail/index.html?announ=lc&code=301018&dannoun=lcdetail&id=845740191934)
- [巨潮资讯 可转债数据中心](http://www.cninfo.com.cn:8080/new/commonUrl?url=disclosure/ipo/bond)
- [东方财富 可转债数据一览表](https://data.eastmoney.com/kzz/default.html)
