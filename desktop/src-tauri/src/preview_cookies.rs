// The Browser panel's cookie jar. WebKit keeps no cookies for the preview frame (a 127.0.0.1 page inside the app's own
// origin is third-party to it), so a dev app's sign-in never stuck. Every request of that page goes through the preview
// proxy (preview.rs), so the proxy keeps the cookies here instead: it takes the dev server's Set-Cookie, sends the
// matching ones back upstream, and the page's script reads and writes `document.cookie` through the proxy.
//
// In memory only, never written to disk or logged; per host like a browser (cookies ignore ports); gone when the app
// quits or on "Clear cookies and site data". A script never sees or overwrites an HttpOnly cookie.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Cookie {
    pub name: String,
    pub value: String,
    pub path: String,
    /// Unix seconds; None: until the app quits.
    pub expires: Option<i64>,
    pub http_only: bool,
}

const MAX_PER_HOST: usize = 300;
const MAX_COOKIE: usize = 4096;

static JAR: LazyLock<Mutex<HashMap<String, Vec<Cookie>>>> = LazyLock::new(Default::default);

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// RFC 6265 path match: the same path, or a sub-path of it.
fn path_matches(cookie: &str, req: &str) -> bool {
    req == cookie || (req.starts_with(cookie) && (cookie.ends_with('/') || req[cookie.len()..].starts_with('/')))
}

/// The default path of a cookie set by a response to `req`: its folder.
fn default_path(req: &str) -> String {
    match req.rfind('/') { Some(0) | None => "/".into(), Some(i) => req[..i].into() }
}

/// Days from 1970-01-01 to a date (proleptic Gregorian).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
}

/// An HTTP date ("Wed, 21 Oct 2026 07:28:00 GMT", also with dashes) as Unix seconds; None when it is not one.
fn http_date(s: &str) -> Option<i64> {
    const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let (mut day, mut month, mut year, mut time) = (None, None, None, None);
    for tok in s.split([' ', ',', '-']).filter(|t| !t.is_empty()) {
        let low = tok.to_ascii_lowercase();
        if tok.contains(':') {
            let p: Vec<i64> = tok.split(':').map(|x| x.parse().ok()).collect::<Option<_>>()?;
            if p.len() == 3 { time = Some(p[0] * 3600 + p[1] * 60 + p[2]) }
        } else if let Some(i) = MONTHS.iter().position(|m| low.starts_with(m)) {
            month = Some(i as i64 + 1)
        } else if let (false, Ok(n)) = (tok.starts_with('+'), tok.parse::<i64>()) {   // "+0000" is a zone, not a year
            if day.is_none() && tok.len() <= 2 { day = Some(n) } else if year.is_none() { year = Some(if n < 70 { 2000 + n } else if n < 100 { 1900 + n } else { n }) }
        }
    }
    let (d, m, y) = (day?, month?, year?);
    if !(1..=31).contains(&d) { return None }
    Some(days_from_civil(y, m, d) * 86400 + time.unwrap_or(0))
}

/// One Set-Cookie value (or a `document.cookie` assignment) as a cookie for a request to `req_path`; None when it is not
/// a valid cookie. `expires` in the past means "delete it".
pub(crate) fn parse(raw: &str, req_path: &str) -> Option<Cookie> {
    if raw.len() > MAX_COOKIE { return None }
    let mut parts = raw.split(';');
    let (name, value) = parts.next()?.split_once('=')?;
    let (name, value) = (name.trim(), value.trim());
    if name.is_empty() || name.bytes().any(|b| b <= b' ' || b == 0x7f || b"()<>@,;:\\\"/[]?={}".contains(&b)) { return None }
    if value.bytes().any(|b| b < b' ' || b == 0x7f) { return None }
    let mut c = Cookie { name: name.into(), value: value.into(), path: default_path(req_path), expires: None, http_only: false };
    let mut max_age = None;
    for attr in parts {
        let (k, v) = attr.split_once('=').map(|(k, v)| (k.trim(), v.trim())).unwrap_or((attr.trim(), ""));
        match k.to_ascii_lowercase().as_str() {
            "path" if v.starts_with('/') => c.path = v.into(),
            "expires" => { if let Some(t) = http_date(v) { c.expires = Some(t) } }   // the last valid one wins (RFC 6265)
            "max-age" => { if let Ok(a) = v.parse::<i64>() { max_age = Some(a) } }
            "httponly" => c.http_only = true,
            _ => {}  // Domain, Secure, SameSite: one host per jar, and the page's hop to the proxy is plain http
        }
    }
    if let Some(a) = max_age { c.expires = Some(if a <= 0 { 0 } else { now().saturating_add(a) }) }
    Some(c)
}

/// Keep a cookie for `host` (or delete it, when it has expired). From a script: an HttpOnly one is refused, and one that
/// would replace an HttpOnly cookie too.
pub(crate) fn store(host: &str, c: Cookie, from_script: bool) {
    if from_script && c.http_only { return }
    let Ok(mut jar) = JAR.lock() else { return };
    let list = jar.entry(host.to_ascii_lowercase()).or_default();
    if let Some(i) = list.iter().position(|x| x.name == c.name && x.path == c.path) {
        if from_script && list[i].http_only { return }
        list.remove(i);
    }
    if c.expires.is_some_and(|t| t <= now()) { return }
    if list.len() >= MAX_PER_HOST { list.remove(0); }
    list.push(c);
}

/// The cookies a request to `path` on `host` carries, as a Cookie header value (longest path first); None when there are
/// none. `script`: only those a page's script may read.
pub(crate) fn header(host: &str, path: &str, script: bool) -> Option<String> {
    let mut jar = JAR.lock().ok()?;
    let list = jar.get_mut(&host.to_ascii_lowercase())?;
    let t = now();
    list.retain(|c| c.expires.is_none_or(|e| e > t));
    let mut hits: Vec<&Cookie> = list.iter().filter(|c| path_matches(&c.path, path) && !(script && c.http_only)).collect();
    hits.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
    (!hits.is_empty()).then(|| hits.iter().map(|c| format!("{}={}", c.name, c.value)).collect::<Vec<_>>().join("; "))
}

/// Forget every cookie (Clear cookies and site data).
pub(crate) fn clear() {
    if let Ok(mut j) = JAR.lock() { j.clear() }
}

/// Tests that clear the whole jar take this, so they never clear another test's cookies halfway.
#[cfg(test)]
pub(crate) static TEST_JAR: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_attributes_and_dates() {
        let c = parse("sid=abc123; Path=/app; HttpOnly; Secure; SameSite=Lax; Domain=localhost", "/app/login").unwrap();
        assert_eq!((c.name.as_str(), c.value.as_str(), c.path.as_str(), c.http_only, c.expires), ("sid", "abc123", "/app", true, None));
        assert_eq!(parse("a=1", "/x/y").unwrap().path, "/x", "the default path is the request's folder");
        assert_eq!(parse("a=1", "/").unwrap().path, "/");
        assert_eq!(http_date("Wed, 21 Oct 2026 07:28:00 GMT"), Some(1792567680));
        assert_eq!(http_date("Thu, 01-Jan-1970 00:00:01 GMT"), Some(1));
        assert_eq!(http_date("soon"), None);
        assert_eq!(http_date("Wed, 21 Oct 2026 07:28:00 +0000"), Some(1792567680), "a numeric zone is not the year");
        assert_eq!(http_date("Wed, 21 Oct 2026 07:28:00 -0000"), Some(1792567680));
        let two = parse("a=1; Expires=Thu, 01 Jan 1970 00:00:01 GMT; Expires=Wed, 21 Oct 2026 07:28:00 GMT", "/").unwrap();
        assert_eq!(two.expires, Some(1792567680), "the last Expires wins");
        assert_eq!(parse("a=1; Max-Age=0; Max-Age=x", "/").unwrap().expires, Some(0), "a bad Max-Age leaves a good one");
        assert_eq!(parse("a=1; Max-Age=0", "/").unwrap().expires, Some(0), "Max-Age wins over Expires");
        for bad in ["", "=1", "no-equals", "a b=1", "a=\u{1}x"] { assert!(parse(bad, "/").is_none(), "{bad:?}") }
        assert!(parse(&format!("a={}", "x".repeat(5000)), "/").is_none(), "too large");
    }

    #[test]
    fn path_matching_is_by_whole_segments() {
        assert!(path_matches("/", "/anything") && path_matches("/app", "/app") && path_matches("/app", "/app/x") && path_matches("/app/", "/app/x"));
        assert!(!path_matches("/app", "/apple") && !path_matches("/app/x", "/app"));
    }

    #[test]
    fn keeps_replaces_and_deletes_and_scripts_never_touch_httponly() {
        let _one = TEST_JAR.lock().unwrap_or_else(|e| e.into_inner());
        let h = "jar-test-a.invalid";
        store(h, parse("a=1; Path=/", "/").unwrap(), false);
        store(h, parse("sid=s; Path=/; HttpOnly", "/").unwrap(), false);
        store(h, parse("deep=d; Path=/app", "/").unwrap(), false);
        assert_eq!(header(h, "/app/page", false).as_deref(), Some("deep=d; a=1; sid=s"), "longest path first");
        assert_eq!(header(h, "/", true).as_deref(), Some("a=1"), "a script sees no HttpOnly cookie");
        store(h, parse("sid=stolen; Path=/", "/").unwrap(), true);
        store(h, parse("x=1; HttpOnly", "/").unwrap(), true);
        assert_eq!(header(h, "/", false).as_deref(), Some("a=1; sid=s"), "a script can neither replace an HttpOnly cookie nor set one");
        store(h, parse("a=2", "/").unwrap(), true);
        assert_eq!(header(h, "/", true).as_deref(), Some("a=2"), "same name and path: replaced");
        store(h, parse("a=; Expires=Thu, 01 Jan 1970 00:00:00 GMT", "/").unwrap(), true);
        assert_eq!(header(h, "/", true), None, "an expired cookie deletes it");
        assert_eq!(header("jar-test-other.invalid", "/", false), None, "each host has its own cookies");
    }
}
