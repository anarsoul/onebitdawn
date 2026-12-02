// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Vasily Khoruzhick

//! The part of the HTTP server that needs no socket: the request head
//! parser, the routes and what each takes and asks for, `admit`, the
//! response buffer's size and the `Window` a page is sent through.

use crate::form::Page;

/// The response buffer, one per listener task: an answer built once
/// (a redirect, a line of text, the JSON) must fit it with its
/// headers, and overflow there is a 500, not a truncation. A page
/// does not have to: it is sent a bufferful at a time through a
/// `Window`. `form` asserts the JSON against it.
pub const RESPONSE_BUF: usize = 2 * 1024;

/// One bufferful of a page too long for the buffer: a `Write` that
/// drops the first `skip` bytes written to it, keeps what then fits
/// `buf` and counts everything. The page is written again for each
/// piece, from the same values, with `skip` moved on by what the last
/// kept; `total` says when that is all of it, and is the same every
/// time unless something the page reads changed in between. Never an
/// error: what does not fit is the next piece's.
pub struct Window<'a> {
    buf: &'a mut [u8],
    skip: usize,
    kept: usize,
    total: usize,
}

impl<'a> Window<'a> {
    pub fn new(buf: &'a mut [u8], skip: usize) -> Self {
        Window { buf, skip, kept: 0, total: 0 }
    }

    /// Bytes of `buf` filled.
    pub fn kept(&self) -> usize {
        self.kept
    }

    /// Bytes written in all: the page's length, once it is written.
    pub fn total(&self) -> usize {
        self.total
    }
}

impl core::fmt::Write for Window<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let bytes = s.as_bytes();
        let at = self.total;
        self.total += bytes.len();
        // The part of `bytes` at or after `skip`, as far as there is room.
        let from = self.skip.saturating_sub(at).min(bytes.len());
        let n = (bytes.len() - from).min(self.buf.len() - self.kept);
        self.buf[self.kept..self.kept + n].copy_from_slice(&bytes[from..from + n]);
        self.kept += n;
        Ok(())
    }
}

/// The longest body of a request that is not an upload: a form or an
/// `/api` post. A longer one is not read, and the socket is closed with
/// no answer. The forms at their worst are measured against it by the
/// tests in `form`: the setup form is the longest, 605 bytes with both
/// of its network names, the password and the timezone full and every
/// byte of them escaped, which 512 did not hold (2026-11-17). No
/// buffer is this long: the body is read into what the head leaves of
/// the firmware's request buffer, and has to fit there as well.
pub const BODY_MAX: usize = 640;

/// The longest head `status_line` writes: `200 OK` with the pages'
/// content type.
pub const HEADERS_MAX: usize = 126;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Method {
    Get,
    Post,
}

/// What a request is for: every route the server has, told from the
/// method, the path and the mode by `route`, and what each takes and
/// asks for. The firmware's `http` does the work of each; what the
/// rules of the pages come to (a `GET` changes nothing, a guarded
/// route is one of the five) is held here, by the tests.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Route {
    /// `GET /` on the access point: the setup form.
    Setup,
    /// `GET` of a page: the three of the forms on the station alone,
    /// `/clips` and `/system` in either mode.
    Page(Page),
    /// `GET /favicon.ico`.
    Favicon,
    /// `GET /tz.js`.
    TzScript,
    /// `GET /api`: the JSON.
    Api,
    /// `GET /update` and `/token`, the pages the system page replaced:
    /// a redirect to it.
    Moved,
    /// `POST /` on the access point: the setup form's save.
    SetupForm,
    /// `POST` of a page's form, on the station.
    Form(Page),
    /// `POST /play`: a preview of the sound in the form.
    Play,
    /// `POST /stop`: the preview's end.
    Stop,
    /// `POST /pin`: a PIN on the panel.
    Pin,
    /// `POST /token`: a new API token.
    Token,
    /// `POST /api`: settings by key.
    ApiSet,
    /// `POST /ap`: a reset into the access point.
    AccessPoint,
    /// `POST /reload`: a reboot.
    Reload,
    /// `POST /scan` on the access point: look for networks again.
    Scan,
    /// `POST /ota`: a firmware image.
    Firmware,
    /// `POST /clips`: a clip pack.
    ClipPack,
    /// Anything else on the access point: the captive portal's
    /// redirect to the setup form.
    Portal,
    /// Anything else on the station.
    NotFound,
}

/// What a route takes of a request's body.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Takes {
    /// Nothing: a body sent with it is read and ignored, and a `POST`
    /// with no `Content-Length` is one with none.
    Nothing,
    /// A form, whole in the request buffer, within `BODY_MAX`; a
    /// `POST` with no `Content-Length` is refused.
    Form,
    /// An upload, left on the socket and read as it is written.
    Stream,
}

/// What a route asks of the request before it acts.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Guard {
    /// Nothing but `admit`.
    Open,
    /// The token for the keys only it may set, `form::Allow`'s; the
    /// rest of the keys are open.
    Keys,
    /// The token or a PIN off the panel, checked before the body is
    /// read and spent only once the body has parsed.
    TokenOrPin,
}

impl Route {
    pub const fn takes(self) -> Takes {
        match self {
            Route::SetupForm | Route::Form(_) | Route::Play | Route::Token | Route::ApiSet => Takes::Form,
            Route::Firmware | Route::ClipPack => Takes::Stream,
            _ => Takes::Nothing,
        }
    }

    pub const fn guard(self) -> Guard {
        match self {
            Route::ApiSet => Guard::Keys,
            Route::Token | Route::AccessPoint | Route::Reload | Route::Firmware | Route::ClipPack => Guard::TokenOrPin,
            _ => Guard::Open,
        }
    }

    /// Whether the route only writes a response: nothing of the clock
    /// is other after it. Every route of a `GET` is such, since an
    /// `<img>` on any site sends one.
    pub const fn reads_only(self) -> bool {
        matches!(
            self,
            Route::Setup | Route::Page(_) | Route::Favicon | Route::TzScript | Route::Api | Route::Moved | Route::Portal | Route::NotFound
        )
    }
}

/// The route of a request. `ap` is the access point's mode, where `/`
/// is the setup form and the settings pages' paths, as any path the
/// server does not know, go the captive portal's way.
pub fn route(method: Method, path: &str, ap: bool) -> Route {
    let form_page = || [Page::Clock, Page::Settings, Page::HomeAssistant].into_iter().find(|page| !ap && page.path() == path);
    let unknown = if ap { Route::Portal } else { Route::NotFound };
    match (method, path) {
        (Method::Get, "/") if ap => Route::Setup,
        (Method::Get, "/system") => Route::Page(Page::System),
        (Method::Get, "/clips") => Route::Page(Page::Clips),
        (Method::Get, "/favicon.ico") => Route::Favicon,
        (Method::Get, "/tz.js") => Route::TzScript,
        (Method::Get, "/api") => Route::Api,
        (Method::Get, "/update" | "/token") => Route::Moved,
        (Method::Get, _) => form_page().map_or(unknown, Route::Page),
        (Method::Post, "/") if ap => Route::SetupForm,
        (Method::Post, "/play") => Route::Play,
        (Method::Post, "/stop") => Route::Stop,
        (Method::Post, "/pin") => Route::Pin,
        (Method::Post, "/token") => Route::Token,
        (Method::Post, "/api") => Route::ApiSet,
        (Method::Post, "/ap") => Route::AccessPoint,
        (Method::Post, "/reload") => Route::Reload,
        (Method::Post, "/scan") if ap => Route::Scan,
        (Method::Post, "/ota") => Route::Firmware,
        (Method::Post, "/clips") => Route::ClipPack,
        (Method::Post, _) => form_page().map_or(unknown, Route::Form),
    }
}

/// The request line, `Content-Length`, `Authorization`, `Host`,
/// `Origin` and whether a `Transfer-Encoding` was given, borrowed from
/// the head.
pub struct Head<'a> {
    pub method: Method,
    pub path: &'a str,
    pub query: &'a str,
    pub authorization: Option<&'a str>,
    /// `None` when the header is absent: a `POST` without it is not an
    /// empty form but a request whose body the server cannot read.
    pub content_length: Option<usize>,
    /// A `Transfer-Encoding` header was present. The server reads no
    /// chunked body and refuses the request.
    pub transfer_encoding: bool,
    /// The name the client asked for, as sent; see `admit`.
    pub host: Option<&'a str>,
    /// The origin of the page that made the request, as a browser says
    /// it on every cross-origin `POST`; see `admit`.
    pub origin: Option<&'a str>,
}

/// Parse the head of a request: the request line and the headers the
/// server reads. `None` for anything but `GET` or `POST`, a
/// `Content-Length` that is not a number, or a second `Host` or
/// `Origin`, which would leave it open which of them was checked.
pub fn parse_head(head: &str) -> Option<Head<'_>> {
    let mut lines = head.split("\r\n");
    let request_line = lines.next()?;
    let mut words = request_line.split(' ');
    let method = match words.next()? {
        "GET" => Method::Get,
        "POST" => Method::Post,
        _ => return None,
    };
    let target = words.next()?;
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut content_length = None;
    let mut authorization = None;
    let mut transfer_encoding = false;
    let mut host = None;
    let mut origin = None;
    for (key, value) in lines.filter_map(|l| l.split_once(':')) {
        if key.eq_ignore_ascii_case("content-length") {
            content_length = Some(value.trim().parse().ok()?);
        } else if key.eq_ignore_ascii_case("authorization") {
            authorization = Some(value.trim());
        } else if key.eq_ignore_ascii_case("transfer-encoding") {
            transfer_encoding = true;
        } else if key.eq_ignore_ascii_case("host") {
            if host.replace(value.trim()).is_some() {
                return None;
            }
        } else if key.eq_ignore_ascii_case("origin") && origin.replace(value.trim()).is_some() {
            return None;
        }
    }
    Some(Head { method, path, query, authorization, content_length, transfer_encoding, host, origin })
}

/// What the clock answers to: its address and its name, for `admit`.
#[derive(Clone, Copy, Debug)]
pub struct Own<'a> {
    /// The clock's IPv4 address, if it has one.
    pub ip: Option<[u8; 4]>,
    /// The hostname setting.
    pub hostname: &'a str,
    /// On the access point the captive DNS answers every name with the
    /// clock, so no name is the clock's own there, only the address.
    pub ap: bool,
}

/// The suffixes the hostname is accepted with, besides bare: the ones
/// a home router gives its DHCP clients. Neither can be registered, so
/// no public name ends in them. The user's list of 2026-11-14.
pub const HOST_SUFFIXES: [&str; 2] = [".lan", ".local"];

/// Why `admit` refused a request.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Refused {
    /// `Host` is not the clock: a name that came to resolve to the
    /// clock's address (DNS rebinding), or a LAN's own domain. A `GET`
    /// is sent to the address; a `POST` is `403`.
    Host,
    /// A `POST` from another site's page: `403`.
    Origin,
}

/// `authority` (a `Host` value, or what follows `http://` in an
/// `Origin`) without its port and trailing dot.
fn name_of(authority: &str) -> &str {
    let name = match authority.rsplit_once(':') {
        Some((name, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => authority,
    };
    name.strip_suffix('.').unwrap_or(name)
}

/// Whether `name` is `ip` in the one form a browser sends: four decimal
/// octets without leading zeros.
fn is_ip(name: &str, ip: [u8; 4]) -> bool {
    let mut parts = name.split('.');
    for octet in ip {
        match parts.next() {
            Some(p) if !p.is_empty() && p.len() <= 3 && (p == "0" || !p.starts_with('0')) && p.bytes().all(|b| b.is_ascii_digit()) => {
                if p.parse() != Ok(octet as u16) {
                    return false;
                }
            }
            _ => return false,
        }
    }
    parts.next().is_none()
}

/// Whether `authority` names the clock: its address, or on the station
/// its hostname, bare or with one of `HOST_SUFFIXES`, in any case.
fn is_own(authority: &str, own: &Own<'_>) -> bool {
    let name = name_of(authority);
    if own.ip.is_some_and(|ip| is_ip(name, ip)) {
        return true;
    }
    if own.ap || own.hostname.is_empty() || name.len() < own.hostname.len() || !name.is_char_boundary(own.hostname.len()) {
        return false;
    }
    let (head, suffix) = name.split_at(own.hostname.len());
    head.eq_ignore_ascii_case(own.hostname) && (suffix.is_empty() || HOST_SUFFIXES.iter().any(|s| suffix.eq_ignore_ascii_case(s)))
}

/// Whether a request is one the clock's own pages or a script made,
/// from the two headers a browser sets and a page cannot.
///
/// `Host` must name the clock (`is_own`) or be absent, as from a client
/// that is no browser: a page served under any other name that
/// resolves to the clock is another origin's page with the clock's
/// address, and would otherwise be let read `/api` and guess the PIN.
/// On a `POST`, `Origin` must be absent (`curl`, the scripts; a browser
/// sends it on every cross-origin post, `null` when it hides it) or
/// `http://` and a name of the clock: a form on another site is
/// otherwise a request the browser sends without asking.
pub fn admit(method: Method, host: Option<&str>, origin: Option<&str>, own: &Own<'_>) -> Result<(), Refused> {
    if host.is_some_and(|h| !is_own(h, own)) {
        return Err(Refused::Host);
    }
    match (method, origin) {
        (Method::Post, Some(o)) if !o.strip_prefix("http://").is_some_and(|a| is_own(a, own)) => Err(Refused::Origin),
        _ => Ok(()),
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    /// Every path the server knows, and some it does not.
    const PATHS: [&str; 20] = [
        "/", "/settings", "/ha", "/clips", "/system", "/favicon.ico", "/tz.js", "/api", "/update", "/token", "/play", "/stop",
        "/pin", "/ap", "/reload", "/scan", "/ota", "/hotspot-detect.html", "/generate_204", "/settings/",
    ];

    #[test]
    fn the_routes_of_the_station() {
        use Method::{Get, Post};
        let table = [
            (Get, "/", Route::Page(Page::Clock)),
            (Get, "/settings", Route::Page(Page::Settings)),
            (Get, "/ha", Route::Page(Page::HomeAssistant)),
            (Get, "/clips", Route::Page(Page::Clips)),
            (Get, "/system", Route::Page(Page::System)),
            (Get, "/favicon.ico", Route::Favicon),
            (Get, "/tz.js", Route::TzScript),
            (Get, "/api", Route::Api),
            (Get, "/update", Route::Moved),
            (Get, "/token", Route::Moved),
            (Post, "/", Route::Form(Page::Clock)),
            (Post, "/settings", Route::Form(Page::Settings)),
            (Post, "/ha", Route::Form(Page::HomeAssistant)),
            (Post, "/clips", Route::ClipPack),
            (Post, "/ota", Route::Firmware),
            (Post, "/play", Route::Play),
            (Post, "/stop", Route::Stop),
            (Post, "/pin", Route::Pin),
            (Post, "/token", Route::Token),
            (Post, "/api", Route::ApiSet),
            (Post, "/ap", Route::AccessPoint),
            (Post, "/reload", Route::Reload),
            // The rescan is the access point's, and a command is no page.
            (Post, "/scan", Route::NotFound),
            (Post, "/system", Route::NotFound),
            (Get, "/ota", Route::NotFound),
            (Get, "/reload", Route::NotFound),
            (Get, "/ap", Route::NotFound),
            (Get, "/pin", Route::NotFound),
            (Get, "/play", Route::NotFound),
            (Get, "/settings/", Route::NotFound),
        ];
        for (method, path, want) in table {
            assert_eq!(route(method, path, false), want, "{method:?} {path}");
        }
    }

    #[test]
    fn the_access_point_has_the_setup_form_and_the_portal() {
        use Method::{Get, Post};
        assert_eq!(route(Get, "/", true), Route::Setup);
        assert_eq!(route(Post, "/", true), Route::SetupForm);
        assert_eq!(route(Post, "/scan", true), Route::Scan);
        // The settings pages are the station's, and a phone's probe is
        // any path at all.
        for path in ["/settings", "/ha", "/hotspot-detect.html", "/generate_204", "/scan"] {
            assert_eq!(route(Get, path, true), Route::Portal, "{path}");
        }
        for path in ["/settings", "/ha", "/system", "/nothing"] {
            assert_eq!(route(Post, path, true), Route::Portal, "{path}");
        }
        // What is not a settings page is the same in both modes.
        for path in PATHS {
            for method in [Get, Post] {
                let (station, ap) = (route(method, path, false), route(method, path, true));
                let moded = matches!(station, Route::Page(Page::Clock | Page::Settings | Page::HomeAssistant) | Route::Form(_) | Route::NotFound);
                assert!(moded || station == ap, "{method:?} {path}: {station:?} on the station, {ap:?} on the access point");
            }
        }
    }

    #[test]
    fn no_get_has_a_side_effect() {
        for ap in [false, true] {
            for path in PATHS {
                let r = route(Method::Get, path, ap);
                assert!(r.reads_only(), "GET {path} is {r:?}");
                assert_eq!(r.takes(), Takes::Nothing, "GET {path}");
                assert_eq!(r.guard(), Guard::Open, "GET {path}: nothing of a GET is worth a PIN");
            }
        }
    }

    #[test]
    fn what_changes_the_clock_for_good_is_guarded() {
        let mut guarded = 0;
        for ap in [false, true] {
            for path in PATHS {
                let r = route(Method::Post, path, ap);
                let must = matches!(r, Route::Token | Route::AccessPoint | Route::Reload | Route::Firmware | Route::ClipPack);
                assert_eq!(r.guard() == Guard::TokenOrPin, must, "POST {path} is {r:?}");
                guarded += usize::from(must);
                // An upload is never open, and only an upload streams.
                assert_eq!(r.takes() == Takes::Stream, matches!(r, Route::Firmware | Route::ClipPack), "POST {path}");
                // The token's keys are `/api`'s alone: a page's form
                // has `form::Allow::PAGE`, the setup form the access
                // point's password.
                assert_eq!(r.guard() == Guard::Keys, r == Route::ApiSet, "POST {path}");
            }
        }
        assert_eq!(guarded, 10, "five routes, in both modes");
    }

    #[test]
    fn a_post_with_no_length_is_refused_only_where_a_form_is_read() {
        // `scripts/reload.sh` and its like send a bare `curl -X POST`.
        for path in ["/reload", "/ap", "/pin", "/scan", "/stop"] {
            for ap in [false, true] {
                assert_eq!(route(Method::Post, path, ap).takes(), Takes::Nothing, "{path}");
            }
        }
        for path in ["/", "/settings", "/ha", "/api", "/play", "/token"] {
            assert_eq!(route(Method::Post, path, false).takes(), Takes::Form, "{path}");
        }
        assert_eq!(route(Method::Post, "/", true).takes(), Takes::Form);
    }

    #[test]
    fn upload_head() {
        let h = parse_head("POST /ota HTTP/1.0\r\nHost: clock\r\ncontent-length: 831488\r\nAUTHORIZATION:  Bearer abc \r\n\r\n").unwrap();
        assert_eq!(h.method, Method::Post);
        assert_eq!(h.path, "/ota");
        assert_eq!(h.query, "");
        assert_eq!(h.content_length, Some(831488));
        assert_eq!(h.authorization, Some("Bearer abc"));
        assert!(!h.transfer_encoding);
        assert_eq!((h.host, h.origin), (Some("clock"), None));
    }

    #[test]
    fn host_and_origin_are_kept_and_never_twice() {
        let h = parse_head("POST / HTTP/1.1\r\nhost: 10.1.1.30:80 \r\nORIGIN: http://evil.example\r\nContent-Length: 0\r\n\r\n").unwrap();
        assert_eq!((h.host, h.origin), (Some("10.1.1.30:80"), Some("http://evil.example")));
        assert!(parse_head("GET / HTTP/1.1\r\nHost: clock\r\nHost: evil.example\r\n\r\n").is_none());
        assert!(parse_head("POST / HTTP/1.1\r\nOrigin: http://clock\r\nOrigin: null\r\n\r\n").is_none());
    }

    const STATION: Own<'static> = Own { ip: Some([10, 1, 1, 30]), hostname: "white-clock", ap: false };
    const AP: Own<'static> = Own { ip: Some([192, 168, 4, 1]), hostname: "white-clock", ap: true };

    #[test]
    fn the_clocks_own_names_are_admitted() {
        for host in [
            "10.1.1.30",
            "10.1.1.30:80",
            "10.1.1.30.",
            "white-clock",
            "WHITE-Clock",
            "white-clock.lan",
            "white-clock.LAN:80",
            "white-clock.local",
            "white-clock.local.",
        ] {
            assert_eq!(admit(Method::Get, Some(host), None, &STATION), Ok(()), "{host}");
            assert_eq!(admit(Method::Post, Some(host), None, &STATION), Ok(()), "{host}, a script");
            let origin = format!("http://{host}");
            assert_eq!(admit(Method::Post, Some(host), Some(&origin), &STATION), Ok(()), "{host}, its own page");
        }
        // No Host at all is no browser.
        assert_eq!(admit(Method::Post, None, None, &STATION), Ok(()));
        // A page opened by name may post to the address: both are the clock.
        assert_eq!(admit(Method::Post, Some("10.1.1.30"), Some("http://white-clock.lan"), &STATION), Ok(()));
        assert_eq!(admit(Method::Get, Some("192.168.4.1"), None, &AP), Ok(()));
        assert_eq!(admit(Method::Post, Some("192.168.4.1"), Some("http://192.168.4.1"), &AP), Ok(()));
    }

    #[test]
    fn other_names_are_refused() {
        for host in [
            "",
            "evil.example",
            "white-clock.evil.example",
            "white-clock.lan.evil.example",
            "white-clock.lan.local",
            "white-clockx",
            "white-clock.lanx",
            "xwhite-clock",
            "white-cloc",
            "10.1.1.31",
            "10.1.1.30.5",
            "10.1.1",
            "010.1.1.30",
            "10.1.1.+30",
            "10.1.1.30:x",
            "[::1]",
            "white-cloc\u{e9}",
            "white-clock\u{e9}",
        ] {
            assert_eq!(admit(Method::Get, Some(host), None, &STATION), Err(Refused::Host), "{host:?}");
            assert_eq!(admit(Method::Post, Some(host), None, &STATION), Err(Refused::Host), "{host:?}");
        }
        // Rebinding: the page and the request agree, and neither is the clock.
        assert_eq!(admit(Method::Post, Some("evil.example"), Some("http://evil.example"), &STATION), Err(Refused::Host));
        // On the access point every name resolves to the clock.
        for host in ["white-clock", "white-clock.lan", "captive.apple.com", "10.1.1.30"] {
            assert_eq!(admit(Method::Get, Some(host), None, &AP), Err(Refused::Host), "{host}");
        }
        // A clock without an address answers to no address.
        let none = Own { ip: None, ..STATION };
        assert_eq!(admit(Method::Get, Some("10.1.1.30"), None, &none), Err(Refused::Host));
        assert_eq!(admit(Method::Get, Some("white-clock.lan"), None, &none), Ok(()));
    }

    #[test]
    fn a_post_from_another_page_is_refused() {
        for origin in [
            "http://evil.example",
            "https://evil.example",
            "null",
            "",
            "https://10.1.1.30",
            "10.1.1.30",
            "http://",
            "http://10.1.1.30/",
            "http://white-clock.evil.example",
            "http://10.1.1.31",
        ] {
            assert_eq!(admit(Method::Post, Some("10.1.1.30"), Some(origin), &STATION), Err(Refused::Origin), "{origin:?}");
            assert_eq!(admit(Method::Post, None, Some(origin), &STATION), Err(Refused::Origin), "{origin:?}, no Host");
            // A GET changes nothing, and a browser sends `Origin` on some.
            assert_eq!(admit(Method::Get, Some("10.1.1.30"), Some(origin), &STATION), Ok(()), "{origin:?}");
        }
        assert_eq!(admit(Method::Post, Some("192.168.4.1"), Some("http://white-clock.lan"), &AP), Err(Refused::Origin));
    }

    #[test]
    fn query_is_split_off_and_headers_are_optional() {
        let h = parse_head("GET /?error=value HTTP/1.1\r\n\r\n").unwrap();
        assert_eq!(h.method, Method::Get);
        assert_eq!(h.path, "/");
        assert_eq!(h.query, "error=value");
        assert_eq!(h.content_length, None, "absent, not zero");
        assert_eq!(h.authorization, None);
        let chunked = parse_head("POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n").unwrap();
        assert!(chunked.transfer_encoding && chunked.content_length.is_none());
        let empty = parse_head("POST / HTTP/1.0\r\nContent-Length: 0\r\n\r\n").unwrap();
        assert_eq!(empty.content_length, Some(0), "an explicit empty body is a body");
        let bare = parse_head("GET /api").unwrap();
        assert_eq!((bare.path, bare.query), ("/api", ""));
    }

    #[test]
    fn refused_heads() {
        assert!(parse_head("").is_none());
        assert!(parse_head("PUT / HTTP/1.0\r\n\r\n").is_none());
        assert!(parse_head("GET\r\n\r\n").is_none(), "no target");
        assert!(parse_head("POST /ota HTTP/1.0\r\nContent-Length: lots\r\n\r\n").is_none());
        assert!(parse_head("POST /ota HTTP/1.0\r\nContent-Length: -1\r\n\r\n").is_none());
    }

    #[test]
    fn upload_is_decided_by_method_and_exact_path() {
        let is_upload = |head: &str| parse_head(head).map(|h| h.method == Method::Post && h.path == "/ota");
        assert_eq!(is_upload("POST /ota HTTP/1.0\r\n\r\n"), Some(true));
        assert_eq!(is_upload("GET /ota HTTP/1.0\r\n\r\n"), Some(false));
        assert_eq!(is_upload("POST /otax HTTP/1.0\r\n\r\n"), Some(false));
        assert_eq!(is_upload("POST /ota?x=1 HTTP/1.0\r\n\r\n"), Some(true));
    }

    /// A page taken in pieces is the page, whatever the piece: one
    /// byte, a size that splits a character of two bytes, more than
    /// the page.
    #[test]
    fn a_window_at_a_time_is_the_whole() {
        use core::fmt::Write;
        let write = |out: &mut Window<'_>| {
            out.write_str("<p>")?;
            let (degrees, word) = (21, "Привет");
            write!(out, "{degrees} °C, {word}")?;
            out.write_str("")?;
            out.write_str("</p>")
        };
        let mut whole = [0u8; 64];
        let mut w = Window::new(&mut whole, 0);
        write(&mut w).unwrap();
        let (kept, total) = (w.kept(), w.total());
        assert_eq!(kept, total);
        let whole = &whole[..total];
        assert_eq!(core::str::from_utf8(whole).unwrap(), "<p>21 °C, Привет</p>");
        for size in [1, 2, 3, 5, 7, total - 1, total, total + 9] {
            let mut joined = [0u8; 64];
            let mut skip = 0;
            let mut passes = 0;
            while skip < total {
                let mut piece = [0u8; 64];
                let mut w = Window::new(&mut piece[..size], skip);
                write(&mut w).unwrap();
                assert_eq!(w.total(), total);
                let kept = w.kept();
                assert_eq!(kept, size.min(total - skip));
                joined[skip..skip + kept].copy_from_slice(&piece[..kept]);
                skip += kept;
                passes += 1;
            }
            assert_eq!(&joined[..total], whole, "pieces of {size}");
            assert_eq!(passes, total.div_ceil(size));
        }
        // Past the end there is nothing, and no room is no error.
        let mut none = [0u8; 4];
        let mut w = Window::new(&mut none, total);
        write(&mut w).unwrap();
        assert_eq!((w.kept(), w.total()), (0, total));
        let mut w = Window::new(&mut [], 0);
        write(&mut w).unwrap();
        assert_eq!((w.kept(), w.total()), (0, total));
    }
}
