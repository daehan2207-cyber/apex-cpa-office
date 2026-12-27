use std::{collections::HashSet, time::Duration};

use reqwest::{header::LOCATION, Client, Response, Url};

use crate::{models::InjectOfferPayload, portfolio::Evidence};

pub struct FeedOffer {
    pub offer: InjectOfferPayload,
    pub evidence: Option<Evidence>,
}

pub fn public_https(input: &str) -> Option<Url> {
    let url = Url::parse(input.trim()).ok()?;
    let host = url.domain()?;
    (url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
        && host.contains('.')
        && !host.ends_with('.')
        && ![".localhost", ".local", ".internal", ".test", ".invalid"]
            .iter()
            .any(|suffix| host.ends_with(suffix)))
    .then_some(url)
}

pub fn sheet_url(input: &str) -> Option<Url> {
    let url = public_https(input)?;
    (url.domain() == Some("docs.google.com") && url.path().starts_with("/spreadsheets/"))
        .then_some(url)
}

async fn get_with_redirects(
    client: &Client,
    mut url: Url,
    allowed_host: impl Fn(&str) -> bool,
) -> Result<Response, CheckError> {
    for _ in 0..6 {
        if public_https(url.as_str()).is_none() || !url.domain().is_some_and(&allowed_host) {
            return Err(CheckError::Permanent(
                "허용되지 않은 HTTPS 링크 또는 이동 주소",
            ));
        }
        let response = client
            .get(url.clone())
            .send()
            .await
            .map_err(|_| CheckError::Temporary("응답 지연 또는 연결 오류"))?;
        if !response.status().is_redirection() {
            return Ok(response);
        }
        url = response
            .headers()
            .get(LOCATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|destination| url.join(destination).ok())
            .ok_or(CheckError::Permanent("이동 주소가 올바르지 않습니다"))?;
    }
    Err(CheckError::Permanent("이동 주소가 너무 많습니다"))
}

pub enum CheckError {
    Temporary(&'static str),
    Permanent(&'static str),
}

pub async fn check_affiliate(
    client: &Client,
    input: &str,
    hosts: &HashSet<String>,
) -> Result<(), CheckError> {
    let url = public_https(input).ok_or(CheckError::Permanent("HTTPS 제휴 링크를 입력하세요"))?;
    let response = tokio::time::timeout(
        Duration::from_secs(20),
        get_with_redirects(client, url, |host| hosts.contains(host)),
    )
    .await
    .map_err(|_| CheckError::Temporary("링크 확인 시간 초과"))??;
    let status = response.status();
    if status.is_success() {
        Ok(())
    } else if status.is_server_error() || status.as_u16() == 429 {
        Err(CheckError::Temporary("제휴 사이트의 일시적인 응답 오류"))
    } else {
        Err(CheckError::Permanent(
            "제휴 사이트가 성공 응답을 반환하지 않았습니다",
        ))
    }
}

pub async fn fetch_offers(client: &Client, input: &str) -> Result<Vec<FeedOffer>, &'static str> {
    let url = sheet_url(input).ok_or("Google Sheets CSV 주소를 설정하세요")?;
    tokio::time::timeout(Duration::from_secs(30), async {
        let mut response = get_with_redirects(client, url, |host| {
            host == "docs.google.com" || host.ends_with(".googleusercontent.com")
        })
        .await
        .map_err(|_| "Google Sheets에 연결할 수 없습니다")?;
        if !response.status().is_success() {
            return Err("Google Sheets가 성공 응답을 반환하지 않았습니다");
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| "CSV 읽기 실패")? {
            if bytes.len() + chunk.len() > 2 * 1024 * 1024 {
                return Err("CSV 크기는 2MB 이하여야 합니다");
            }
            bytes.extend_from_slice(&chunk);
        }
        parse_offers(&bytes)
    })
    .await
    .map_err(|_| "Google Sheets 요청 시간 초과")?
}

fn parse_offers(csv: &[u8]) -> Result<Vec<FeedOffer>, &'static str> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .trim(csv::Trim::All)
        .from_reader(csv);
    let mut offers = Vec::new();
    for record in reader.records() {
        let row = record.map_err(|_| "CSV 형식이 올바르지 않습니다")?;
        let (Some(title), Some(category), Some(payout), Some(link)) =
            (row.get(0), row.get(1), row.get(2), row.get(3))
        else {
            continue;
        };
        if title.eq_ignore_ascii_case("title") || title == "상품명" {
            continue;
        }
        let Ok(payout) = payout.parse::<u64>() else {
            continue;
        };
        let Some(mut link) = public_https(link) else {
            continue;
        };
        link.set_fragment(None);
        if title.is_empty()
            || title.chars().count() > 120
            || category.is_empty()
            || category.chars().count() > 60
            || payout == 0
            || link.as_str().len() > 2048
        {
            continue;
        }
        let evidence = row
            .get(4)
            .zip(row.get(5))
            .zip(row.get(6))
            .and_then(|((facts, parameter), cost)| Evidence::from_csv(facts, parameter, cost));
        offers.push(FeedOffer {
            offer: InjectOfferPayload {
                title: Some(title.into()),
                category: Some(category.into()),
                payout: Some(payout),
                affiliate_url: Some(link.into()),
                epc: None,
            },
            evidence,
        });
    }
    Ok(offers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn google_csv_preserves_quoted_commas_and_skips_invalid_rows() {
        let csv = "상품명,카테고리,단가,제휴링크URL\r\n\"상품, 요약\",금융,18000,https://example.com/offer#section\r\n오류,기타,abc,https://example.com/bad\r\n";
        let rows = parse_offers(csv.as_bytes()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].offer.title.as_deref(), Some("상품, 요약"));
        assert_eq!(
            rows[0].offer.affiliate_url.as_deref(),
            Some("https://example.com/offer")
        );
    }
}
