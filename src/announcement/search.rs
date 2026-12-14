use super::*;

pub fn search(
    client: &Client,
    event: &IpoEvent,
    from: NaiveDate,
    to: NaiveDate,
    cancelled: &dyn Fn() -> bool,
) -> Result<SearchOutput> {
    ensure_not_cancelled(cancelled)?;
    if event.is_bond() {
        // 可转债公告在巨潮按正股代码归档，上交所/深交所股票公告接口无法按转债代码检索，
        // 因此沪深债券统一走巨潮全站检索，并按正股代码归档。
        let column = match event.exchange {
            Exchange::Shanghai => "sse",
            _ => "szse",
        };
        return search_cninfo_bond(
            client,
            event,
            from,
            to,
            column,
            "cninfo-announcement",
            cancelled,
        )
        .map(|result| result.output("巨潮"));
    }
    match event.exchange {
        Exchange::Shanghai => search_sse(client, event, from, to, cancelled),
        Exchange::Shenzhen => search_cninfo_market(
            client,
            event,
            from,
            to,
            "szse",
            "cninfo-announcement",
            cancelled,
        )
        .map(|result| result.output("巨潮")),
        Exchange::Beijing => {
            search_bse(client, event, from, to, cancelled).map(|result| result.output("北交所"))
        }
        _ => Ok(SearchOutput::direct(Vec::new())),
    }
}
