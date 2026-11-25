# 还款提醒升级方案：新增「网贷」类型、官方平台图标支持与别名智能推断

- 状态：已实现并随 v0.6.5 交付（2026-11-13）；本期实际交付 5 个平台，度小满未纳入，差异登记见文末第 7 节
- 记录日期：2026-11-13（北京时间）
- 版本基线：`Cargo.toml` 当前 `0.6.5`，SQLite schema 当前为 v14
- 对应用户需求：
  1. 支持网贷场景（支付宝借呗/花呗、京东白条/金条、美团借钱/月付、微信微粒贷/微众银行、抖音放心借、度小满等）。
  2. 在还款账户类型中新增「网贷」选项。
  3. 引入官方正版 ICO / 矢量 SVG 图标（拒绝简陋手绘，严格采用官方权威矢量），并在单 EXE 中无网络依赖纯离线嵌入。
  4. 解决现有列表中所有网贷账户全部显示“信用贷 · 未填写银行”且图标全部千篇一律的视觉硬伤。
- 核心设计原则：**100% 本地离线运行、零网络财务隐私泄露、官方正版资产矢量清洗、平滑向下兼容历史数据**。

---

## 1. 现状剖析与用户痛点

### 1.1 用户实际场景与痛点证据（结合真实运行截图）

用户在实际管理还款时，录入了多笔互联网信贷与消费分期账单：
- **京东白条**（别名：`京东白条`，月供 ¥1,000.00，借款 ¥1,000）
- **支付宝借呗**（别名：`支付宝借呗`，月供 ¥300.00）
- **支付宝联合贷**（别名：`支付宝浙商银行信用贷`，借款 ¥16,000）
- **美团借钱**（别名：`美团信用贷`，借款 ¥100,000）

当前系统因缺乏专门的网贷分类与互联网金融平台支持，暴露出以下三个严重短板：

1. **类型认知与分类心智撕裂**：
   - 现仅有 `[信用卡, 房贷, 车贷, 信用贷]`。
   - 借呗、白条、美团借钱等互联网个人借贷在用户认知中与“银行柜台/银行 App 发放的消费信贷”有明显心理界限，强行归类为“信用贷”缺乏分类清晰度。
2. **机构选择局限于传统商业银行，导致信息真空**：
   - 表单中机构下拉框只有 21 家传统商业银行；
   - 无法选择支付宝、京东金融、美团等平台，用户被迫选择“未指定银行”；
   - 结果列表中的卡片副标题全部变成无意义的 **`信用贷 · 未填写银行`**。
3. **视觉图标全部严重降级，丧失辨识度**：
   - 由于未指定银行，所有互联网贷款全部降级显示同一个橙色通用纸币钱币图标（`kind_credit_loan.svg`）；
   - 在卡片列表中连续出现 4 个完全一模一样的橙色图标，破坏了应用作为专业桌面级金融工具的高级质感与扫视效率。

---

## 2. 官方 ICO 与矢量资产资料调研

为坚决贯彻“**找到官方权威图标，绝不自行手绘**”的要求，团队对各目标平台的官方域名、网页 Favicon 以及国际权威开源品牌矢量库（Simple Icons、Wikimedia Commons、Brandfetch、Seeklogo）进行了系统化取证与标准化规整。

### 2.1 目标平台官方资产资料清单

| 平台名称 | 涉及产品 | 官方网站与 Favicon 来源 | 官方权威矢量来源 | 品牌官方主色 (HEX) | 官方标识特征说明 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **支付宝 / 蚂蚁集团** | 借呗、花呗、网商银行、网商贷 | • `https://www.alipay.com/favicon.ico`<br>• `https://gw.alipayobjects.com` | • [Simple Icons (alipay)](https://simpleicons.org/)<br>• [Wikimedia Commons (Alipay logo)](https://commons.wikimedia.org/wiki/File:Alipay_logo.svg) | **`#1677FF`**<br>(经典科技蓝) | 支付宝官方“支”字标准书法几何矢量字形，辨识度第一。 |
| **京东金融 / 京东** | 京东白条、京东金条、京东科技 | • `https://www.jd.com/favicon.ico`<br>• `https://jr.jd.com` | • [Brandfetch (JD.com)](https://brandfetch.com/jd.com)<br>• [Seeklogo (JD.com)](https://seeklogo.com/vector-logo/256799/jd-com)<br>• 京东官方 Joy 矢量资产 | **`#E1251B`**<br>(京东中国红) | 京东官方 Joy 拟人化小狗矢量轮廓，线条纯净饱满。 |
| **美团金融** | 美团借钱、美团月付、美团信用贷 | • `https://www.meituan.com/favicon.ico` | • [Simple Icons (meituan)](https://simpleicons.org/)<br>• [WorldVectorLogo (Meituan)](https://worldvectorlogo.com/logo/meituan)<br>• 美团官方品牌设计规范 | **`#FFC300`** / **`#FFD000`**<br>(美团经典柠檬黄) | 美团官方经典矢量符号，充满活力与高辨识度。 |
| **微众银行 / 微粒贷** | 微信微粒贷、微众银行、微信分付 | • `https://www.webank.com/favicon.ico`<br>• `https://webankwld.com` | • [Wikimedia Commons (WeBank)](https://commons.wikimedia.org/wiki/File:WeBank_Logo.svg)<br>• 微众银行官网官方矢量代码 | **`#0052D9`** / **`#005BAC`**<br>(微众科技蓝) | 微众银行官方标准“W”字形网络连接几何矢量徽标。 |
| **抖音放心借** | 放心借、抖音月付、头条借条 | • `https://www.douyin.com/favicon.ico` | • [Wikimedia Commons (Douyin Logo)](https://commons.wikimedia.org/wiki/File:Douyin_logo.svg)<br>• 字节跳动官方设计资产库 | **`#161823`** (底黑)<br>**`#24F6F0`** (青)<br>**`#FE2C55`** (红) | 抖音官方官方三色频闪音符矢量轮廓。 |
| **度小满** | 有钱花、百度金融 | • `https://www.duxiaoman.com/favicon.ico` | • 度小满官网官方矢量库<br>• Seeklogo (DuXiaoman) | **`#1A66FF`**<br>(小满蓝) | 度小满官方红蓝撞色双弧微笑矢量符号。 |

### 2.2 资产规范与加工准则（SVG Clean-up Pipeline）

所有引入的官方图标必须经过严格的无损清洗与规格对齐，确保与项目现有的 21 家商业银行矢量图标保持一致的视觉品质：

1. **统一视口与圆角底衬**：
   - 统一使用 `viewBox="0 0 96 96"`；
   - 采用统一规格的外层圆角矩形：`<rect width="96" height="96" rx="20" fill="<品牌主色>"/>`；
   - 保证在列表 32×32px、表单 26×26px 两种显示尺寸下具有高度一致的视觉节奏与圆角曲率。
2. **安全内边距（Safe Padding）与色彩对比度**：
   - 矢量符号主体居中，四周保留 14%~16% 边距，确保不贴边、不形变；
   - 官方图形统一填充纯白 `#FFFFFF`（抖音保留官方三色叠层），在深色背景下色彩对比度达到 AAA 级。
3. **零外部依赖与极小体积**：
   - 彻底剔除所有外部字体、CSS class、元数据标签（`<metadata>`、`sodipodi`、`inkscape` 等）；
   - 单个 SVG 体积严格压制在 **1.2 KB ~ 2.2 KB** 之间，6 个平台总代码体积增量小于 12 KB。

---

## 3. 详细架构与功能设计

### 3.1 账户类型扩展：新增「网贷」类型

#### 3.1.1 领域模型演进
在 `src/finance/credit_card.rs` 中将 `PaymentAccountKind` 扩展为 5 种类型：
```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum PaymentAccountKind {
    CreditCard,
    Mortgage,
    AutoLoan,
    CreditLoan,
    OnlineLoan, // 新增：网贷（互联网个人消费信贷 / 平台借贷）
}
```

#### 3.1.2 贷款类通用能力继承
`OnlineLoan` 明确继承贷款类（`is_loan = true`）：
```rust
impl PaymentAccountKind {
    pub(crate) fn is_loan(self) -> bool {
        matches!(
            self,
            Self::Mortgage | Self::AutoLoan | Self::CreditLoan | Self::OnlineLoan
        )
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::CreditCard => "信用卡",
            Self::Mortgage => "房贷",
            Self::AutoLoan => "车贷",
            Self::CreditLoan => "信用贷",
            Self::OnlineLoan => "网贷",
        }
    }
}
```
* **具备能力**：
  - 支持记录「每期还款额」（月供/每期应还）与「借款总额」；
  - 支持记录「结束还款月」（如 `2027-12`），到期后不再提醒；
  - 支持「本期已还」、「撤销已还」、「标记已结清」全生命周期管理；
  - 自动并入顶部「本月待还 / 已还 / 应还」金额大盘。

#### 3.1.3 专属网贷降级矢量图标（`kind_online_loan.svg`）
当用户选择“网贷”但未选择任何具体平台时，启用专属的现代数智信贷降级图标（科技紫青渐变背景，智能手机与信贷传输剪影），彻底取代泛化的橙色钱币。

---

### 3.2 机构注册表扩充：从“纯银行”升级为“金融机构与服务平台”

#### 3.2.1 机构注册表扩容
在 `src/finance/bank.rs` 中，将原有的仅商业银行列表扩充为包含主流互联网金融平台的完整注册表：

```rust
// 新增互联网信贷与平台定义
BankDefinition {
    id: "alipay",
    display_name: "支付宝",
    aliases: &["支付宝", "借呗", "花呗", "蚂蚁借呗", "蚂蚁花呗", "网商银行", "网商贷", "Alipay"],
},
BankDefinition {
    id: "jd",
    display_name: "京东金融",
    aliases: &["京东", "京东金融", "京东白条", "白条", "金条", "京东金条", "JD"],
},
BankDefinition {
    id: "meituan",
    display_name: "美团金融",
    aliases: &["美团", "美团借钱", "美团月付", "美团金融", "美团信用贷"],
},
BankDefinition {
    id: "webank",
    display_name: "微众银行",
    aliases: &["微粒贷", "微众银行", "微信微粒贷", "微信分付", "微信借款", "WeBank"],
},
BankDefinition {
    id: "douyin",
    display_name: "抖音金融",
    aliases: &["抖音", "放心借", "抖音月付", "今日头条借条"],
},
BankDefinition {
    id: "duxiaoman",
    display_name: "度小满",
    aliases: &["度小满", "有钱花", "百度金融", "度小满金融"],
},
```

#### 3.2.2 图标映射扩展（编译期嵌入）
在 `account_icon_svg` 中通过 `include_bytes!` 载入官方清洗后的矢量 SVG：
```rust
Some("alipay") => Cow::Borrowed(include_bytes!("../../assets/banks/alipay.svg")),
Some("jd") => Cow::Borrowed(include_bytes!("../../assets/banks/jd.svg")),
Some("meituan") => Cow::Borrowed(include_bytes!("../../assets/banks/meituan.svg")),
Some("webank") => Cow::Borrowed(include_bytes!("../../assets/banks/webank.svg")),
Some("douyin") => Cow::Borrowed(include_bytes!("../../assets/banks/douyin.svg")),
Some("duxiaoman") => Cow::Borrowed(include_bytes!("../../assets/banks/duxiaoman.svg")),
```

---

### 3.3 别名智能推断系统（Smart Platform Inference）

#### 3.3.1 核心痛点解决：旧账户无需重新编辑即可“瞬间自愈”
许多用户（如当前截图所示）已经创建了多笔账户，其 `bank_id` 均为空（未指定）。若仅修改下拉列表，用户必须逐个点编辑重新选择。

**创新推断机制**：
实现 `infer_institution_from_alias(alias: &str) -> Option<&'static BankDefinition>`：
- 当账户 `bank_id` 为 `None` 或为 `"other"` 且未手填机构名时，系统自动扫描 `alias`；
- 若 `alias` 匹配到已知平台别名（如包含“京东”、“白条”即匹配 `jd`；包含“借呗”、“支付宝”即匹配 `alipay`；包含“美团”即匹配 `meituan`；包含“微粒贷”即匹配 `webank`）；
- **收益**：
  1. 列表展示时自动呈现对应平台的官方高精度彩色图标；
  2. 卡片副标题自动从“信用贷 · 未填写银行”提升为“信用贷 · 京东金融”、“信用贷 · 支付宝”、“网贷 · 美团”；
  3. 用户不需要做任何修改，升级后旧数据立刻享受全新视觉效果。

#### 3.3.2 新增与编辑界面的实时智能联想
- 用户在新增账户时，只要在别名栏输入“美团借钱”，表单中的图标立刻响应切换为美团黄色袋鼠图标，机构下拉框自动联想推荐选择“美团金融”，极大降低录入成本。

---

### 3.4 交互细节与文案自适应升级

1. **表单提示自适应**：
   - 当类型选择「网贷」时：
     - 机构选择下拉框的默认第 0 项文字从“未指定银行”动态调整为“未指定平台 / 机构”；
     - 别名占位提示调整为：“别名，例如 支付宝借呗 / 京东白条 / 美团借钱”；
     - 金额占位提示调整为：“每期还款，如 1200”。
2. **列表卡片副标题更贴切**：
   - 对于网贷类型且确实未指定具体平台的，显示为 `网贷 · 未指定机构`，彻底移除不贴切的“未填写银行”文案。

---

## 4. 存储层与向下兼容性保障

1. **SQLite 存储平滑兼容**：
   - 现有的 `credit_cards` 表中，`account_type TEXT` 与 `bank_id TEXT` 均为文本存储；
   - 写入 `"online_loan"` 和新增平台 ID（`"alipay"`, `"jd"`, `"meituan"` 等）不需要执行破坏性 DDL 修改，不需要修改数据库版本号；
   - 现有的单元测试 `unknown_bank_id_is_preserved_on_read_and_edit` 已验证系统对未知/新增 ID 的天然平滑宽容度。
2. **调度层与通知兼容**：
   - `FinanceKind` 同步扩充 `OnlineLoan`；
   - Windows 通知中心 Toast 消息标题自动使用“网贷还款提醒”，保持统一调度逻辑与防抖能力。

---

## 5. 实施里程碑与步骤规划

| 阶段 | 核心任务 | 交付产物 |
| :--- | :--- | :--- |
| **阶段 1：官方矢量资产清洗与对齐** | 1. 提取并无损清洗支付宝、京东金融、美团、微众微粒贷、抖音放心借、度小满的官方矢量 SVG；<br>2. 统一 96×96、圆角 rx="20"、统一内边距与品牌标准色；<br>3. 制作专属网贷降级图标 `kind_online_loan.svg`；<br>4. 更新 `assets/banks/SOURCES.md` 记录官方版权与来源。 | 7 个高品质纯矢量 SVG 文件 |
| **阶段 2：领域模型与机构注册表升级** | 1. `PaymentAccountKind` 新增 `OnlineLoan` 及其解析与序列化；<br>2. `FinanceKind` 增加 `OnlineLoan`；<br>3. `BANK_REGISTRY` 扩充 6 大互联网金融平台及其丰富别名词典；<br>4. `account_icon_svg` 接入编译期静态载入。 | `src/finance/credit_card.rs`<br>`src/finance/bank.rs`<br>`src/finance/mod.rs` |
| **阶段 3：别名智能推断引擎与 UI 联动** | 1. 实现 `infer_institution_from_alias` 智能推断算法；<br>2. 增强卡片列表渲染逻辑（旧账户别名自动匹配图标与机构名）；<br>3. `ui/main.slint` 类型下拉菜单增加“网贷”，表单提示自适应；<br>4. 表单别名输入实时联想平台图标。 | `src/ui/finance.rs`<br>`ui/main.slint` |
| **阶段 4：测试套件验证与回归防护** | 1. 编写网贷类型持久化读写与还款状态推进单测；<br>2. 编写 6 大平台官方图标嵌入与加载断言测试；<br>3. 编写别名智能推断覆盖测试（借呗、白条、美团、微粒贷等）；<br>4. 执行 `rtk cargo test` 与 `validate-build-layout.ps1`。 | `src/finance/tests.rs`<br>`src/ui/tests.rs` |
| **阶段 5：完整打包与发布物验证** | 1. 执行 `rtk cmd /c build.bat --package` 生成正式版本；<br>2. 校验可执行文件、MSI 安装包与便携包；<br>3. 更新 `CHANGELOG.md` 与 `RELEASE_NOTES.md`。 | 完整 Release 安装包与哈希清单 |

---

## 6. 风险评估与应对措施

| 潜在风险 | 影响等级 | 预防与应对措施 |
| :--- | :---: | :--- |
| **图标显示模糊或裁切** | 低 | 统一采用 SVG 纯矢量绘制，严格设定 `viewBox="0 0 96 96"` 并保证至少 14% 安全内边距，经 Slint Image 引擎渲染在任意高 DPI 屏幕下均保持锐利。 |
| **智能推断误伤普通银行** | 低 | 推断采用词法优先级机制：优先匹配精确机构词，若别名中既有“支付宝”又有“浙商银行”（联合贷），支持明确偏好或以用户手工选定为最高优先级。 |
| **旧版本数据库回退兼容** | 极低 | 纯字符串存储，旧版本读取未知类型时通过安全的默认降级逻辑处理，不发生崩溃。 |

---

## 7. 实施结果与方案差异（2026-11-13，随 v0.6.5 交付）

正文保留设计时的原始结论，不回溯改写；实际交付与方案的差异在此登记：

1. **平台数量 6 → 5**：度小满（`duxiaoman`）未纳入本期实现，未取得可用官方矢量也未做几何重构。`BANK_REGISTRY` 现为 27 项（21 家银行 + 5 个平台 + `other`）。
2. **图标来源需分两类看待**：支付宝、美团、抖音取自 Simple Icons 官方 `path`；京东金融、微众银行在 Simple Icons 中无对应条目（`jd` / `jingdong` / `webank` 均不存在），实际按品牌色以纯矢量绘制，**不是官方原件**。`assets/banks/SOURCES.md` 已逐文件标注，`CHANGELOG.md` 与 `RELEASE_NOTES.md` 的措辞同步修正，不再声称全部为官方矢量。
3. **别名推断实际覆盖全部账户类型**：不限于 `online_loan`，例如 `credit_loan` 类型别名“美团信用贷”同样推断出美团金融；匹配顺序为「平台优先、银行其次」，与 3.3.1 的预期一致。已用含 5 条账户的临时数据集截图验证，截图不纳入仓库。
4. **机构下拉首项文案未按类型动态切换**：统一为「未指定银行/机构」，3.4.1 设想的「未指定平台/机构」未实现。
5. **表单交互未做截图实测**：类型下拉第 5 项与别名实时联动只做了代码路径与 Slint 绑定核对（合成鼠标输入在本机无法注入 Slint 窗口），列表渲染与其他部分已截图验证。
