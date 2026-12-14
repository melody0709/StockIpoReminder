use super::*;
use chrono::Datelike;
use std::{fs, path::Path};

#[test]
fn declared_charset_parses_content_type_parameters() {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        reqwest::header::CONTENT_TYPE,
        reqwest::header::HeaderValue::from_static("application/json; Charset=\"GBK\""),
    );
    assert_eq!(declared_charset(&headers).as_deref(), Some("gbk"));
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        reqwest::header::CONTENT_TYPE,
        reqwest::header::HeaderValue::from_static("application/json"),
    );
    assert_eq!(declared_charset(&headers), None);
}

#[test]
fn decode_response_bytes_only_honors_declared_gb_charsets() {
    assert_eq!(decode_response_bytes(b"plain", None).unwrap(), "plain");
    let gb_bytes = vec![0xD6, 0xD0]; // “中”的 GBK 编码
    assert_eq!(
        decode_response_bytes(&gb_bytes, Some("gb2312".into())).unwrap(),
        "中"
    );
    // 无声明的非法 UTF-8：不猜测，报错并带 hex 诊断
    let error = decode_response_bytes(&gb_bytes, None)
        .unwrap_err()
        .to_string();
    assert!(error.contains("D6"), "unexpected error: {error}");
    assert!(error.contains("未声明"));
    // 未知 charset 同样不兜底
    assert!(decode_response_bytes(&gb_bytes, Some("big5".into())).is_err());
}

fn fixture(path: &str) -> String {
    fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/collectors")
            .join(path),
    )
    .unwrap()
}

#[test]
fn parses_all_collector_fixtures() {
    let fetched = crate::core::at(
        NaiveDate::from_ymd_opt(2026, 8, 24).unwrap(),
        crate::model::time(12, 0),
    );
    assert!(
        !parse_eastmoney(&fixture("eastmoney-20260824.json"), fetched)
            .unwrap()
            .is_empty()
    );
    assert!(
        !parse_sse(&fixture("sse-20260824.json"), fetched)
            .unwrap()
            .is_empty()
    );
    assert!(
        !parse_cninfo(&fixture("cninfo-20260824.json"), fetched)
            .unwrap()
            .is_empty()
    );
    let (page0, _) = parse_bse_page(&fixture("bse-page0-20260824.jsonp"), fetched).unwrap();
    let (page1, _) = parse_bse_page(&fixture("bse-page1-20260824.jsonp"), fetched).unwrap();
    assert!(!page0.is_empty() || !page1.is_empty());
}

#[test]
fn parses_convertible_bond_fixtures_with_bond_identity_and_window_scope() {
    let fetched = crate::core::at(
        NaiveDate::from_ymd_opt(2026, 12, 10).unwrap(),
        crate::model::time(12, 0),
    );
    let today = fetched.date_naive();
    let (candidates, detail_count) = parse_cninfo_bond_list(
        &fixture("cninfo-bond-list-20261210.json"),
        fetched,
        bond_window(today),
    )
    .unwrap();
    // 样本 3 条，其中佐力转债申购日超出「近 30 天」窗口，只保留窗口内的 2 条。
    assert_eq!(detail_count, 2);
    assert_eq!(candidates.len(), 2);
    let bond = candidates
        .iter()
        .find(|candidate| candidate.security_code.as_deref() == Some("113712"))
        .unwrap();
    assert_eq!(bond.exchange, Exchange::Shanghai);
    assert_eq!(bond.board, Board::Main);
    assert_eq!(bond.security_kind, SecurityKind::ConvertibleBond);
    assert_eq!(
        bond.apply_date,
        Some(NaiveDate::from_ymd_opt(2026, 11, 23).unwrap())
    );
    // 可转债中签结果日即缴款日（T+2），不得按股票 T+3 推断。
    assert_eq!(
        bond.payment_date,
        Some(NaiveDate::from_ymd_opt(2026, 11, 25).unwrap())
    );
    assert_eq!(bond.ballot_date, bond.payment_date);
    assert_eq!(
        bond.listing_date,
        Some(NaiveDate::from_ymd_opt(2026, 12, 14).unwrap())
    );
    assert_eq!(bond.issue_price, Some(100.0));
    assert_eq!(bond.lot_size, None);
    assert!(bond.required_market_value.is_none());
    assert!(bond.required_cash.is_none());
    let meta = bond.bond_meta.as_ref().unwrap();
    // 巨潮发行规模单位是万元，必须换算成亿元才能与东财对齐。
    assert_eq!(meta.issuance_scale, Some(5.5));
    assert_eq!(meta.conversion_price, Some(66.46));
    assert_eq!(meta.underlying_code.as_deref(), Some("603163"));
    assert_eq!(meta.underlying_name.as_deref(), Some("圣晖集成"));

    let (event_candidates, event_details) =
        parse_cninfo_bond_event(&fixture("cninfo-bond-event-20261210.json"), fetched).unwrap();
    assert_eq!(event_details, 1);
    assert_eq!(event_candidates.len(), 1);
    assert_eq!(event_candidates[0].security_code.as_deref(), Some("113712"));
    assert_eq!(event_candidates[0].apply_date, bond.apply_date);

    let eastmoney =
        parse_eastmoney_bond(&fixture("eastmoney-bond-20261210.json"), fetched).unwrap();
    assert_eq!(eastmoney.len(), 2);
    let bond = eastmoney
        .iter()
        .find(|candidate| candidate.security_code.as_deref() == Some("113712"))
        .unwrap();
    assert_eq!(bond.apply_code.as_deref(), Some("754163"));
    assert_eq!(bond.max_apply_quantity, Some(1000));
    assert_eq!(bond.payment_date, bond.ballot_date);
    assert_eq!(
        bond.ballot_date,
        Some(NaiveDate::from_ymd_opt(2026, 11, 25).unwrap())
    );
    assert_eq!(
        bond.bond_meta.as_ref().unwrap().rating.as_deref(),
        Some("AA-")
    );
}

#[test]
fn bond_queries_are_bounded_to_the_announcement_window() {
    let today = NaiveDate::from_ymd_opt(2026, 12, 10).unwrap();
    assert_eq!(
        bond_window(today),
        (
            NaiveDate::from_ymd_opt(2026, 11, 10).unwrap(),
            NaiveDate::from_ymd_opt(2026, 12, 24).unwrap()
        )
    );
    let url = url::Url::parse(&eastmoney_bond_url(today, 2).unwrap()).unwrap();
    let params: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
    assert_eq!(
        params.get("filter").map(String::as_str),
        Some("(PUBLIC_START_DATE>='2026-11-10')(PUBLIC_START_DATE<='2026-12-24')")
    );
    assert_eq!(
        params.get("reportName").map(String::as_str),
        Some("RPT_BOND_CB_LIST")
    );
    assert_eq!(params.get("pageNumber").map(String::as_str), Some("2"));
    // 申购日只落在交易日：按日扫描必须跳过周末，且必须包含今天。
    let dates = bond_event_scan_dates(today);
    assert!(dates.contains(&today));
    assert!(
        dates
            .iter()
            .all(|date| date.weekday().number_from_monday() < 6)
    );
}

#[test]
fn cninfo_bond_list_and_event_merge_per_code() {
    let fetched = crate::core::at(
        NaiveDate::from_ymd_opt(2026, 12, 10).unwrap(),
        crate::model::time(12, 0),
    );
    let list_item = bond_candidate(
        "cninfo-bond",
        200,
        fetched,
        "113712".into(),
        "圣晖转债".into(),
        None,
        Some(NaiveDate::from_ymd_opt(2026, 11, 23).unwrap()),
        Some(NaiveDate::from_ymd_opt(2026, 11, 25).unwrap()),
        Some(NaiveDate::from_ymd_opt(2026, 12, 14).unwrap()),
        Some(100.0),
        None,
        Some(BondMeta {
            issuance_scale: Some(5.5),
            conversion_price: Some(66.46),
            ..BondMeta::default()
        }),
    )
    .unwrap();
    let event_item = bond_candidate(
        "cninfo-bond",
        200,
        fetched,
        "113712".into(),
        "圣晖转债".into(),
        Some("754163".into()),
        Some(NaiveDate::from_ymd_opt(2026, 11, 23).unwrap()),
        Some(NaiveDate::from_ymd_opt(2026, 11, 25).unwrap()),
        Some(NaiveDate::from_ymd_opt(2026, 12, 14).unwrap()),
        None,
        None,
        Some(BondMeta {
            issuance_scale: Some(99.0),
            conversion_price: Some(1.0),
            rating: Some("AA-".into()),
            underlying_code: Some("603163".into()),
            underlying_name: Some("圣晖集成".into()),
        }),
    )
    .unwrap();

    // 同一来源的两个视角必须合并成一条，否则 reconcile 会把字段差异判成数据冲突。
    let merged = merge_by_code(vec![list_item.clone()], vec![event_item.clone()]);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].apply_code.as_deref(), Some("754163"));
    assert_eq!(merged[0].issue_price, Some(100.0));
    let meta = merged[0].bond_meta.as_ref().unwrap();
    assert_eq!(meta.issuance_scale, Some(5.5));
    assert_eq!(meta.conversion_price, Some(66.46));
    assert_eq!(meta.rating.as_deref(), Some("AA-"));
    assert_eq!(meta.underlying_code.as_deref(), Some("603163"));
    assert_eq!(meta.underlying_name.as_deref(), Some("圣晖集成"));

    // 反向覆盖其余组合：前两项从 None 补齐，后三项保留 primary 的已有值。
    let mut reverse_primary = list_item.clone();
    reverse_primary.bond_meta = Some(BondMeta {
        rating: Some("AAA".into()),
        underlying_code: Some("600000".into()),
        underlying_name: Some("列表正股".into()),
        ..BondMeta::default()
    });
    let reversed = merge_by_code(vec![reverse_primary], vec![event_item]);
    let meta = reversed[0].bond_meta.as_ref().unwrap();
    assert_eq!(meta.issuance_scale, Some(99.0));
    assert_eq!(meta.conversion_price, Some(1.0));
    assert_eq!(meta.rating.as_deref(), Some("AAA"));
    assert_eq!(meta.underlying_code.as_deref(), Some("600000"));
    assert_eq!(meta.underlying_name.as_deref(), Some("列表正股"));

    // 事件接口独有的债券不能被丢弃。
    let mut only_event = list_item.clone();
    only_event.security_code = Some("111027".into());
    let merged = merge_by_code(vec![list_item], vec![only_event]);
    assert_eq!(merged.len(), 2);
}

#[test]
fn cninfo_bond_event_failures_keep_candidates_and_retry_after() {
    let today = now_china().date_naive();
    let retry_after = now_china() + chrono::Duration::minutes(12);
    let list_raw = serde_json::json!([{
        "bondCode": "113712",
        "bondName": "列表转债",
        "subscribeDate": today
    }])
    .to_string();
    let event_raw = serde_json::json!({
        "subscribe": [{
            "secCode": "111027",
            "secName": "事件转债",
            "subscribeDate": today
        }]
    })
    .to_string();
    let mut event_page = 0usize;
    let output = collect_cninfo_bond_with(&|| false, |url| {
        if url == CNINFO_BOND_LIST_URL {
            return Ok(list_raw.clone());
        }
        event_page += 1;
        match event_page {
            1 => Err(HttpStatusError {
                status: 429,
                host: "www.cninfo.com.cn".into(),
                retry_after: Some(retry_after),
            }
            .into()),
            2 => Ok("not-json".into()),
            3 => Ok(event_raw.clone()),
            _ => Ok(serde_json::json!({"subscribe": []}).to_string()),
        }
    })
    .unwrap();

    assert_eq!(output.candidates.len(), 2);
    assert!(
        output
            .candidates
            .iter()
            .any(|candidate| candidate.security_code.as_deref() == Some("113712"))
    );
    assert!(
        output
            .candidates
            .iter()
            .any(|candidate| candidate.security_code.as_deref() == Some("111027"))
    );
    assert_eq!(output.audit.state(), HealthState::Warning);
    assert_eq!(output.audit.issues.len(), 2);
    assert!(
        output
            .audit
            .issues
            .iter()
            .any(|issue| issue.contains("请求失败"))
    );
    assert!(
        output
            .audit
            .issues
            .iter()
            .any(|issue| issue.contains("解析失败"))
    );
    assert_eq!(output.retry_after, Some(retry_after));
}

#[test]
fn bond_rows_without_apply_date_are_rejected_and_audited() {
    let fetched = crate::core::at(
        NaiveDate::from_ymd_opt(2026, 12, 10).unwrap(),
        crate::model::time(12, 0),
    );
    let event_raw =
        r#"{"subscribe":[{"secCode":"113999","secName":"测试转债","subscribeDate":null}]}"#;
    let (event_candidates, event_details) = parse_cninfo_bond_event(event_raw, fetched).unwrap();
    assert!(event_candidates.is_empty());
    let event_audit = collector_audit(None, event_details, event_candidates.len());
    assert_eq!(event_audit.detail_count, 1);
    assert_eq!(event_audit.accepted_count, 0);
    assert_eq!(event_audit.state(), HealthState::Warning);

    let eastmoney_raw = r#"{"success":true,"result":{"count":1,"pages":1,"data":[{"SECURITY_CODE":"113999","SECURITY_NAME_ABBR":"测试转债","PUBLIC_START_DATE":null}]}}"#;
    let eastmoney_candidates = parse_eastmoney_bond(eastmoney_raw, fetched).unwrap();
    assert!(eastmoney_candidates.is_empty());
    let (declared_count, detail_count, _) = eastmoney_page_counts(eastmoney_raw).unwrap();
    let eastmoney_audit = collector_audit(declared_count, detail_count, eastmoney_candidates.len());
    assert_eq!(eastmoney_audit.detail_count, 1);
    assert_eq!(eastmoney_audit.accepted_count, 0);
    assert_eq!(eastmoney_audit.state(), HealthState::Warning);
}

#[test]
fn cninfo_bond_merge_keeps_audit_healthy_and_still_flags_rejected_rows() {
    // 同一只债券同时出现在列表与事件里：按代码合并后审计不能误报覆盖不完整。
    let detail_count = audited_detail_count(2, 2, 1);
    assert_eq!(detail_count, 1);
    let audit = collector_audit(None, detail_count, 1);
    assert!(
        audit.issues.is_empty(),
        "unexpected issues: {:?}",
        audit.issues
    );
    assert_eq!(audit.state(), HealthState::Healthy);

    // 真正被拒的行（范围内但缺名称等）仍要让审计告警。
    let audit = collector_audit(None, audited_detail_count(3, 2, 1), 1);
    assert_eq!(audit.detail_count, 2);
    assert_eq!(audit.accepted_count, 1);
    assert_eq!(audit.state(), HealthState::Warning);
}

#[test]
fn non_convertible_bond_prefixes_stay_out_of_scope() {
    let fetched = crate::core::at(
        NaiveDate::from_ymd_opt(2026, 12, 10).unwrap(),
        crate::model::time(12, 0),
    );
    let raw = r#"[{"bondCode":"132001","bondName":"测试可交换债","subscribeDate":"2026-12-09","winningDate":"2026-12-11","ipoDate":"2026-12-25"},{"bondCode":"113999","bondName":"测试转债","subscribeDate":"2026-12-09","winningDate":"2026-12-11","ipoDate":"2026-12-25"}]"#;
    let (candidates, detail_count) =
        parse_cninfo_bond_list(raw, fetched, bond_window(fetched.date_naive())).unwrap();
    // 可交换债属于明确排除范围：不计入明细，也不产生候选。
    assert_eq!(detail_count, 1);
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].security_code.as_deref(), Some("113999"));
}

#[test]
fn collector_audit_detects_declared_detail_and_parser_count_mismatches() {
    let raw = fixture("sse-20260824.json");
    let fetched = crate::core::at(
        NaiveDate::from_ymd_opt(2026, 8, 24).unwrap(),
        crate::model::time(12, 0),
    );
    let accepted = parse_sse(&raw, fetched).unwrap().len();
    let (declared, details) = response_counts("sse", &raw).unwrap();
    let healthy = collector_audit(declared, details, accepted);
    assert_eq!(healthy.state(), HealthState::Healthy);
    assert!(healthy.summary().is_none());

    let truncated = collector_audit(Some(2), 1, 1);
    assert_eq!(truncated.state(), HealthState::Warning);
    assert!(truncated.summary().unwrap().contains("声明 2 条"));

    let rejected = collector_audit(None, 2, 1);
    assert_eq!(rejected.state(), HealthState::Warning);
    assert!(rejected.summary().unwrap().contains("仅 1 条通过"));
}

#[test]
fn collector_queries_are_bounded_to_the_reminder_scope() {
    let today = NaiveDate::from_ymd_opt(2026, 8, 26).unwrap();
    assert_eq!(
        ipo_window(today),
        (
            NaiveDate::from_ymd_opt(2026, 6, 27).unwrap(),
            NaiveDate::from_ymd_opt(2026, 10, 25).unwrap()
        )
    );

    let eastmoney = url::Url::parse(&eastmoney_url(today, 2).unwrap()).unwrap();
    let eastmoney: std::collections::HashMap<_, _> = eastmoney.query_pairs().into_owned().collect();
    assert_eq!(
        eastmoney.get("filter").map(String::as_str),
        Some("(APPLY_DATE>='2026-06-27')(APPLY_DATE<='2026-10-25')")
    );
    assert_eq!(
        eastmoney.get("columns").map(String::as_str),
        Some(EASTMONEY_COLUMNS)
    );
    assert_eq!(eastmoney.get("pageNumber").map(String::as_str), Some("2"));
    assert_eq!(eastmoney.get("pageSize").map(String::as_str), Some("100"));

    let sse = url::Url::parse(&sse_url(3).unwrap()).unwrap();
    let sse: std::collections::HashMap<_, _> = sse.query_pairs().into_owned().collect();
    assert_eq!(sse.get("isIssue").map(String::as_str), Some("1"));
    assert_eq!(sse.get("pageHelp.cacheSize").map(String::as_str), Some("1"));
    assert_eq!(sse.get("pageHelp.pageNo").map(String::as_str), Some("3"));
    assert_eq!(
        sse.get("pageHelp.pageSize").map(String::as_str),
        Some("100")
    );
}

#[test]
fn eastmoney_empty_window_is_a_healthy_empty_result() {
    let raw =
        r#"{"version":null,"result":null,"success":false,"message":"返回数据为空","code":9201}"#;
    let fetched = crate::core::at(
        NaiveDate::from_ymd_opt(2026, 8, 26).unwrap(),
        crate::model::time(12, 0),
    );
    assert!(parse_eastmoney(raw, fetched).unwrap().is_empty());
    assert_eq!(response_counts("eastmoney", raw).unwrap(), (Some(0), 0));
    assert_eq!(collector_audit(Some(0), 0, 0).state(), HealthState::Healthy);
}

#[test]
fn combined_pages_keep_a_parseable_schema_snapshot() {
    let raw = combine_raw_pages(vec![
        r#"{"page":{"first":1}}"#.to_owned(),
        r#"callback([{"second":2}])"#.to_owned(),
    ]);
    assert!(serde_json::from_str::<Value>(&raw).is_ok());
    assert_ne!(schema_fingerprint(&raw), sha256(b""));
}

#[test]
fn rejects_html_and_non_allowlisted_hosts() {
    assert!(parse_sse("<html>WAF</html>", crate::core::now_china()).is_err());
    assert!(ensure_allowed("https://example.com/file.pdf", true).is_err());
    assert!(ensure_allowed("http://www.sse.com.cn/file.pdf", true).is_err());
    assert!(ensure_allowed("https://query.sse.com.cn/query", true).is_ok());
    assert!(ensure_allowed("https://static.sse.com.cn/file.pdf", true).is_ok());
    assert!(ensure_allowed("https://www.cninfo.com.cn/query", true).is_ok());
}

#[test]
fn parses_retry_after_delta_seconds_and_http_date() {
    use reqwest::header::HeaderValue;

    let now = crate::core::at(
        NaiveDate::from_ymd_opt(2026, 8, 26).unwrap(),
        crate::model::time(12, 0),
    );
    assert_eq!(
        parse_retry_after(Some(&HeaderValue::from_static("120")), now),
        Some(now + chrono::Duration::minutes(2))
    );
    assert_eq!(
        parse_retry_after(
            Some(&HeaderValue::from_static("Wed, 26 Aug 2026 04:05:00 GMT")),
            now,
        ),
        Some(now + chrono::Duration::minutes(5))
    );
    assert_eq!(
        parse_retry_after(Some(&HeaderValue::from_static("-1")), now),
        None
    );
    assert_eq!(
        parse_retry_after(Some(&HeaderValue::from_static("86401")), now),
        None
    );
    assert_eq!(
        parse_retry_after(
            Some(&HeaderValue::from_static("Wed, 02 Sep 2026 04:05:00 GMT")),
            now,
        ),
        None
    );
}

#[test]
fn malformed_jsonp_and_oversized_streams_return_errors_without_panicking() {
    assert!(unwrap_jsonp(")(").is_err());
    assert!(unwrap_jsonp("foo)bar(baz").is_err());

    let not_cancelled = || false;
    let mut exact = std::io::Cursor::new(b"1234".to_vec());
    assert_eq!(
        read_limited(&mut exact, 4, Some(&not_cancelled)).unwrap(),
        b"1234"
    );
    let mut oversized = std::io::Cursor::new(b"12345".to_vec());
    assert!(read_limited(&mut oversized, 4, Some(&not_cancelled)).is_err());
}

#[test]
fn read_limited_stops_promptly_when_cancelled() {
    struct InfiniteOnes;
    impl Read for InfiniteOnes {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            for byte in buf.iter_mut() {
                *byte = 1;
            }
            Ok(buf.len())
        }
    }

    // 前 3 次 read 检查放行，第 4 次取消：读取循环必须立即停止并返回
    // 可识别的取消错误，而不是一直读到体积上限。
    let cancel_after = std::cell::Cell::new(3usize);
    let cancelled = || {
        if cancel_after.get() > 0 {
            cancel_after.set(cancel_after.get() - 1);
            false
        } else {
            true
        }
    };
    let mut reader = InfiniteOnes;
    let error = read_limited(&mut reader, u64::MAX, Some(&cancelled)).unwrap_err();
    assert!(error.to_string().contains("同步已取消"));
    assert_eq!(cancel_after.get(), 0);
}

#[test]
fn time_probe_hosts_are_not_business_data_hosts() {
    assert!(ensure_allowed("https://www.microsoft.com/", false).is_err());
    assert!(ensure_allowed("https://www.cloudflare.com/", true).is_err());
    assert!(!business_redirect_allowed(
        &url::Url::parse("https://www.microsoft.com/").unwrap()
    ));
    assert!(time_redirect_allowed(
        &url::Url::parse("https://www.microsoft.com/").unwrap()
    ));
}

#[test]
fn low_frequency_probe_targets_are_allowlisted_and_source_specific() {
    for source in [
        "eastmoney",
        "sse",
        "cninfo",
        "bse",
        "cninfo-bond",
        "eastmoney-bond",
        "sse-announcement",
        "cninfo-announcement",
        "bse-announcement",
    ] {
        let url = source_probe_url(source).unwrap();
        assert!(ensure_allowed(url, false).is_ok(), "source={source}");
    }
    assert!(source_probe_url("unknown").is_none());
}
