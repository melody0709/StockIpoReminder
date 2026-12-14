use super::*;

use chrono::Datelike;

/// 可转债只在发行公告后（约 T-2 ~ T-4）才出现在公开数据里，
/// 因此采集窗口只覆盖「近 30 天 + 未来 14 天」，不做长期预告。
const BOND_WINDOW_PAST_DAYS: i64 = 30;
const BOND_EVENT_SCAN_DAYS: i64 = 14;
const CNINFO_BOND_REFERER: &str = "http://www.cninfo.com.cn/new/commonUrl?url=disclosure/ipo/bond";
pub(crate) const CNINFO_BOND_LIST_URL: &str = "https://www.cninfo.com.cn/new/bond/queryBondList";
const CNINFO_BOND_EVENT_URL: &str = "https://www.cninfo.com.cn/new/bond/queryEvent";
const BOND_COLUMNS: &str = "SECURITY_CODE,SECURITY_NAME_ABBR,CORRECODE,PUBLIC_START_DATE,BOND_START_DATE,LISTING_DATE,ACTUAL_ISSUE_SCALE,ISSUE_PRICE,ONLINE_GENERAL_AAU,RATING,CONVERT_STOCK_CODE,SECURITY_SHORT_NAME,INITIAL_TRANSFER_PRICE";

pub(crate) fn bond_window(today: NaiveDate) -> (NaiveDate, NaiveDate) {
    (
        today - chrono::Duration::days(BOND_WINDOW_PAST_DAYS),
        today + chrono::Duration::days(BOND_EVENT_SCAN_DAYS),
    )
}

/// 申购日只会落在交易日，周末扫描必然为空，直接跳过以减少请求数。
pub(crate) fn bond_event_scan_dates(today: NaiveDate) -> Vec<NaiveDate> {
    (0..=BOND_EVENT_SCAN_DAYS)
        .map(|offset| today + chrono::Duration::days(offset))
        .filter(|date| date.weekday().number_from_monday() < 6)
        .collect()
}

pub fn collect_cninfo_bond(
    client: &Client,
    cancelled: &dyn Fn() -> bool,
) -> Result<CollectorOutput> {
    collect_cninfo_bond_with(cancelled, |url| {
        get_text(client, url, Some(CNINFO_BOND_REFERER), cancelled)
    })
}

pub(crate) fn collect_cninfo_bond_with(
    cancelled: &dyn Fn() -> bool,
    mut fetch: impl FnMut(&str) -> Result<String>,
) -> Result<CollectorOutput> {
    let started = now_china();
    let today = started.date_naive();
    let window = bond_window(today);
    ensure_not_cancelled(cancelled)?;
    let list_raw = fetch(CNINFO_BOND_LIST_URL)?;
    ensure_not_cancelled(cancelled)?;
    let (list_candidates, mut scoped_rows) = parse_cninfo_bond_list(&list_raw, started, window)?;
    let mut candidate_rows = list_candidates.len();
    let mut merged = merge_by_code(list_candidates, Vec::new());
    let mut raws = vec![list_raw];
    let mut event_issues = Vec::new();
    let mut retry_after = None;
    for date in bond_event_scan_dates(today) {
        ensure_not_cancelled(cancelled)?;
        let url = format!(
            "{CNINFO_BOND_EVENT_URL}?queryDate={}",
            date.format("%Y-%m-%d")
        );
        // 单日事件失败只记录并继续：列表已经提供了主要候选，
        // 不能因为某一天 429/超时就把整个来源连同已解析的列表结果一起丢掉。
        match fetch(&url) {
            Ok(raw) => match parse_cninfo_bond_event(&raw, started) {
                Ok((page_candidates, page_details)) => {
                    candidate_rows += page_candidates.len();
                    merged = merge_by_code(merged, page_candidates);
                    scoped_rows += page_details;
                    raws.push(raw);
                }
                Err(error) => {
                    let issue = format!("cninfo-bond 事件 {date} 解析失败：{error:#}");
                    crate::operations::log("WARN", &issue);
                    event_issues.push(issue);
                }
            },
            Err(error) => {
                let upstream_retry_after = retry_after_from_error(&error);
                if upstream_retry_after > retry_after {
                    retry_after = upstream_retry_after;
                }
                let issue = format!("cninfo-bond 事件 {date} 请求失败：{error:#}");
                crate::operations::log("WARN", &issue);
                event_issues.push(issue);
            }
        }
    }
    let detail_count = audited_detail_count(scoped_rows, candidate_rows, merged.len());
    let mut output = output_with_counts(
        "cninfo-bond",
        started,
        combine_raw_pages(raws),
        merged,
        None,
        detail_count,
    );
    output.audit.issues.extend(event_issues);
    output.retry_after = retry_after;
    Ok(output)
}

/// 列表与事件会为同一只债券各产出一条候选，合并后 `accepted` 必然小于范围内明细行数。
/// 审计的 `detail_count` 需要扣掉被合并掉的重复行，否则正常的按代码合并会被误报成
/// 「N 条明细中仅 M 条通过身份和必填字段校验」；真正被拒的行（缺名称等）仍会告警。
pub(crate) fn audited_detail_count(
    scoped_rows: usize,
    candidate_rows: usize,
    merged_rows: usize,
) -> usize {
    let duplicates = candidate_rows.saturating_sub(merged_rows);
    scoped_rows.saturating_sub(duplicates)
}

pub fn parse_cninfo_bond_list(
    raw: &str,
    fetched: ChinaDateTime,
    window: (NaiveDate, NaiveDate),
) -> Result<(Vec<Candidate>, usize)> {
    let root: Value = serde_json::from_str(raw)?;
    let rows = root.as_array().context("巨潮可转债列表响应不是数组")?;
    let mut candidates = Vec::new();
    let mut detail_count = 0usize;
    for item in rows {
        // 只保留沪深可转债：代码前缀无法识别（例如可交换债）属于范围外，不计入明细。
        let Some(code) = text(item, "bondCode") else {
            continue;
        };
        if detect_bond_exchange(Some(&code)) == Exchange::Unknown {
            continue;
        }
        let apply_date = date(item, "subscribeDate");
        if !apply_date.is_some_and(|value| value >= window.0 && value <= window.1) {
            continue;
        }
        detail_count += 1;
        let Some(name) = text(item, "bondName") else {
            continue;
        };
        let Some(candidate) = bond_candidate(
            "cninfo-bond",
            200,
            fetched,
            code,
            name,
            None,
            apply_date,
            date(item, "winningDate"),
            date(item, "ipoDate"),
            number(item, "bondPrice", true),
            None,
            bond_meta(
                // 巨潮发行规模单位是万元，统一换算成亿元。
                number(item, "issuanceScale", true).map(|value| value / 10_000.0),
                number(item, "conversionPrice", true),
                None,
                text(item, "secCode"),
                text(item, "secName"),
            ),
        ) else {
            continue;
        };
        candidates.push(candidate);
    }
    Ok((candidates, detail_count))
}

/// 按日事件接口的 `subscribe` 桶给出「当天申购」的债券完整日程，
/// 是发现「已公告未申购」债券的主要路径。
pub fn parse_cninfo_bond_event(
    raw: &str,
    fetched: ChinaDateTime,
) -> Result<(Vec<Candidate>, usize)> {
    let root: Value = serde_json::from_str(raw)?;
    let rows = root
        .get("subscribe")
        .and_then(Value::as_array)
        .context("巨潮可转债事件响应缺少 subscribe")?;
    let mut candidates = Vec::new();
    let mut detail_count = 0usize;
    for item in rows {
        let Some(code) = text(item, "secCode") else {
            continue;
        };
        if detect_bond_exchange(Some(&code)) == Exchange::Unknown {
            continue;
        }
        detail_count += 1;
        let Some(name) = text(item, "secName") else {
            continue;
        };
        let Some(candidate) = bond_candidate(
            "cninfo-bond",
            200,
            fetched,
            code,
            name,
            None,
            date(item, "subscribeDate"),
            date(item, "winningDate"),
            date(item, "ipoDate"),
            None,
            None,
            bond_meta(
                number(item, "issuanceScale", true).map(|value| value / 10_000.0),
                None,
                None,
                text(item, "companyCode"),
                text(item, "companyShortName"),
            ),
        ) else {
            continue;
        };
        candidates.push(candidate);
    }
    Ok((candidates, detail_count))
}

pub(crate) fn eastmoney_bond_url(today: NaiveDate, page: usize) -> Result<String> {
    let (from, to) = bond_window(today);
    let filter = format!(
        "(PUBLIC_START_DATE>='{}')(PUBLIC_START_DATE<='{}')",
        from.format("%Y-%m-%d"),
        to.format("%Y-%m-%d")
    );
    let mut url = url::Url::parse("https://datacenter-web.eastmoney.com/api/data/v1/get")?;
    url.query_pairs_mut()
        .append_pair("reportName", "RPT_BOND_CB_LIST")
        .append_pair("columns", BOND_COLUMNS)
        .append_pair("sortColumns", "PUBLIC_START_DATE,SECURITY_CODE")
        .append_pair("sortTypes", "-1,-1")
        .append_pair("pageNumber", &page.to_string())
        .append_pair("pageSize", &EASTMONEY_PAGE_SIZE.to_string())
        .append_pair("source", "WEB")
        .append_pair("client", "WEB")
        .append_pair("filter", &filter);
    Ok(url.into())
}

pub fn collect_eastmoney_bond(
    client: &Client,
    cancelled: &dyn Fn() -> bool,
) -> Result<CollectorOutput> {
    let started = now_china();
    let mut page = 1usize;
    let mut total_pages = 1usize;
    let mut declared_count = None;
    let mut detail_count = 0usize;
    let mut raws = Vec::new();
    let mut candidates = Vec::new();
    while page <= total_pages && page <= MAX_BOUNDED_PAGES {
        ensure_not_cancelled(cancelled)?;
        let url = eastmoney_bond_url(started.date_naive(), page)?;
        let raw = get_text(client, &url, None, cancelled)?;
        ensure_not_cancelled(cancelled)?;
        let (page_declared, page_details, pages) = eastmoney_page_counts(&raw)?;
        declared_count = declared_count.or(page_declared);
        detail_count += page_details;
        total_pages = pages;
        candidates.extend(parse_eastmoney_bond(&raw, started)?);
        raws.push(raw);
        page += 1;
    }
    Ok(output_with_counts(
        "eastmoney-bond",
        started,
        combine_raw_pages(raws),
        candidates,
        declared_count,
        detail_count,
    ))
}

pub fn parse_eastmoney_bond(raw: &str, fetched: ChinaDateTime) -> Result<Vec<Candidate>> {
    let root: Value = serde_json::from_str(raw)?;
    if eastmoney_empty(&root) {
        return Ok(Vec::new());
    }
    if root.get("success").and_then(Value::as_bool) == Some(false) {
        bail!("东方财富可转债响应 success=false");
    }
    let data = root
        .pointer("/result/data")
        .and_then(Value::as_array)
        .context("东方财富可转债响应缺少 result.data")?;
    Ok(data
        .iter()
        .filter_map(|item| {
            let code = text(item, "SECURITY_CODE")?;
            let name = text(item, "SECURITY_NAME_ABBR")?;
            let ballot_date = date(item, "BOND_START_DATE");
            bond_candidate(
                "eastmoney-bond",
                100,
                fetched,
                code,
                name,
                text(item, "CORRECODE"),
                date(item, "PUBLIC_START_DATE"),
                ballot_date,
                date(item, "LISTING_DATE"),
                number(item, "ISSUE_PRICE", true),
                integer(item, "ONLINE_GENERAL_AAU", 1.0, true),
                bond_meta(
                    number(item, "ACTUAL_ISSUE_SCALE", true),
                    number(item, "INITIAL_TRANSFER_PRICE", true),
                    text(item, "RATING"),
                    text(item, "CONVERT_STOCK_CODE"),
                    text(item, "SECURITY_SHORT_NAME"),
                ),
            )
        })
        .collect())
}

fn bond_meta(
    issuance_scale: Option<f64>,
    conversion_price: Option<f64>,
    rating: Option<String>,
    underlying_code: Option<String>,
    underlying_name: Option<String>,
) -> Option<BondMeta> {
    let meta = BondMeta {
        issuance_scale,
        conversion_price,
        rating,
        underlying_code,
        underlying_name,
    };
    (meta != BondMeta::default()).then_some(meta)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn bond_candidate(
    source: &str,
    priority: i32,
    fetched: ChinaDateTime,
    code: String,
    name: String,
    apply_code: Option<String>,
    apply_date: Option<NaiveDate>,
    ballot_date: Option<NaiveDate>,
    listing_date: Option<NaiveDate>,
    issue_price: Option<f64>,
    max_apply_quantity: Option<i64>,
    bond_meta: Option<BondMeta>,
) -> Option<Candidate> {
    if apply_date.is_none() {
        return None;
    }
    let exchange = detect_bond_exchange(Some(&code));
    if exchange == Exchange::Unknown {
        return None;
    }
    Some(Candidate {
        source: source.to_owned(),
        priority,
        fetched_at: fetched,
        published_at: None,
        exchange,
        board: detect_bond_board(exchange, Some(&code)),
        security_kind: SecurityKind::ConvertibleBond,
        security_code: Some(code),
        apply_code,
        legacy_code: None,
        name: Some(name),
        apply_date,
        issue_price,
        // 申购单位固定为 1 手（10 张，1000 元），不来自数据源，交给界面文案表达。
        lot_size: None,
        max_apply_quantity,
        // 信用申购：无需市值，申购当日也不缴款。
        required_market_value: None,
        required_cash: None,
        ballot_date,
        // 可转债中签结果日即缴款日：T+2 日终前足额缴款。
        payment_date: ballot_date,
        listing_date,
        status: status_from_dates(apply_date, fetched.date_naive(), false, false),
        announcement_url: None,
        sessions: Vec::new(),
        bond_meta,
    })
}

/// 巨潮列表与按日事件是同一来源的两个视角，会为同一只债券各产出一条候选。
/// `reconcile_candidates` 的冲突检测不区分来源，若两条候选在同一字段上取值不同
/// （例如两个接口对上市日的更新时点不一致），会被误判为数据冲突并抬升事件版本。
/// 这里按债券代码先合并成一条：列表优先，事件只补列表缺失的字段。
pub(crate) fn merge_by_code(primary: Vec<Candidate>, secondary: Vec<Candidate>) -> Vec<Candidate> {
    let mut merged = std::collections::BTreeMap::<String, Candidate>::new();
    for candidate in primary {
        if let Some(code) = candidate.security_code.clone() {
            merged.insert(code, candidate);
        }
    }
    for candidate in secondary {
        let Some(code) = candidate.security_code.clone() else {
            continue;
        };
        match merged.get_mut(&code) {
            Some(existing) => {
                if existing.apply_code.is_none() {
                    existing.apply_code = candidate.apply_code;
                }
                if existing.name.is_none() {
                    existing.name = candidate.name;
                }
                if existing.apply_date.is_none() {
                    existing.apply_date = candidate.apply_date;
                }
                if existing.issue_price.is_none() {
                    existing.issue_price = candidate.issue_price;
                }
                if existing.max_apply_quantity.is_none() {
                    existing.max_apply_quantity = candidate.max_apply_quantity;
                }
                if existing.ballot_date.is_none() {
                    existing.ballot_date = candidate.ballot_date;
                    existing.payment_date = candidate.payment_date;
                }
                if existing.listing_date.is_none() {
                    existing.listing_date = candidate.listing_date;
                }
                if let Some(candidate_meta) = candidate.bond_meta {
                    let existing_meta = existing.bond_meta.get_or_insert_with(BondMeta::default);
                    if existing_meta.issuance_scale.is_none() {
                        existing_meta.issuance_scale = candidate_meta.issuance_scale;
                    }
                    if existing_meta.conversion_price.is_none() {
                        existing_meta.conversion_price = candidate_meta.conversion_price;
                    }
                    if existing_meta.rating.is_none() {
                        existing_meta.rating = candidate_meta.rating;
                    }
                    if existing_meta.underlying_code.is_none() {
                        existing_meta.underlying_code = candidate_meta.underlying_code;
                    }
                    if existing_meta.underlying_name.is_none() {
                        existing_meta.underlying_name = candidate_meta.underlying_name;
                    }
                }
            }
            None => {
                merged.insert(code, candidate);
            }
        }
    }
    merged.into_values().collect()
}
