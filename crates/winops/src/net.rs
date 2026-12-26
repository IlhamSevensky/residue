//! Fetches a file over HTTPS with Windows' own client, so Windows' certificates and
//! proxy settings count. Only used to look for and download new versions of Residue.

use residue_core::channel::Channel;
use residue_quarantine::OpError;
use windows::core::PCWSTR;
use windows::Win32::Networking::WinHttp::*;

use crate::{from_win, wide};

/// Why nothing came back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetError {
    /// The page isn't there; for the newest release: there is none yet.
    NotFound,
    Offline,
    /// GitHub answered, but not with what was asked for.
    Status(u32),
    TooBig,
    Stopped,
}

impl NetError {
    pub fn plain(&self) -> String {
        match self {
            NetError::NotFound => "GitHub doesn't have this file.".into(),
            NetError::Offline => {
                "Residue couldn't reach GitHub. Check your internet connection, then try again."
                    .into()
            }
            NetError::Status(403 | 429) => {
                "GitHub gets too many questions from this network now. Try again in an hour.".into()
            }
            NetError::Status(n) => format!("GitHub answered with an error ({n}). Try again later."),
            NetError::TooBig => "The file from GitHub is not the expected one.".into(),
            NetError::Stopped => "The download was stopped.".into(),
        }
    }
}

impl From<NetError> for OpError {
    fn from(e: NetError) -> Self {
        OpError::Refused(e.plain())
    }
}

/// A WinHTTP handle that closes itself.
struct Net(*mut core::ffi::c_void);

impl Net {
    fn new(h: *mut core::ffi::c_void) -> Result<Self, NetError> {
        if h.is_null() {
            Err(NetError::Offline)
        } else {
            Ok(Net(h))
        }
    }
}

impl Drop for Net {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and still open.
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

struct Address<'a> {
    secure: bool,
    host: &'a str,
    port: u16,
    path: &'a str,
}

/// Only HTTPS. Staging builds also take this PC itself, for tests.
fn parse(url: &str) -> Option<Address<'_>> {
    let (secure, rest) = match url.strip_prefix("https://") {
        Some(r) => (true, r),
        None => (
            false,
            url.strip_prefix("http://127.0.0.1:").map(|_| &url[7..])?,
        ),
    };
    if !secure && Channel::current() == Channel::Prod {
        return None;
    }
    let slash = rest.find('/')?;
    let (place, path) = rest.split_at(slash);
    let (host, port) = match place.split_once(':') {
        Some((h, p)) => (h, p.parse().ok()?),
        None => (place, 443),
    };
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '.' || c == '-';
    let ok =
        !host.is_empty() && host.chars().all(plain) && path.chars().all(|c| c.is_ascii_graphic());
    ok.then_some(Address {
        secure,
        host,
        port,
        path,
    })
}

/// The whole answer, up to `limit` bytes. `progress` gets the bytes so far and
/// returns false to stop.
pub fn get(
    url: &str,
    accept: &str,
    limit: u64,
    progress: &dyn Fn(u64) -> bool,
) -> Result<Vec<u8>, NetError> {
    let at = parse(url).ok_or(NetError::Offline)?;
    let offline = |e: windows::core::Error| {
        let _ = from_win(e);
        NetError::Offline
    };
    // The name says which program asks, and nothing else: no version, no PC.
    let agent = wide("Residue");
    let (host, path, verb) = (wide(at.host), wide(at.path), wide("GET"));
    let mut headers = wide(format!("Accept: {accept}"));
    headers.pop();
    // SAFETY: every string is zero-terminated or has its length passed, and outlives
    // its call; the handles close themselves, the inner ones first.
    unsafe {
        let session = Net::new(WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 30_000).map_err(offline)?;
        let server = Net::new(WinHttpConnect(session.0, PCWSTR(host.as_ptr()), at.port, 0))?;
        let flags = if at.secure {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let request = Net::new(WinHttpOpenRequest(
            server.0,
            PCWSTR(verb.as_ptr()),
            PCWSTR(path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        ))?;
        WinHttpSendRequest(request.0, Some(&headers), None, 0, 0, 0).map_err(offline)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(offline)?;
        let (mut status, mut len) = (0u32, 4u32);
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut status).cast()),
            &mut len,
            std::ptr::null_mut(),
        )
        .map_err(offline)?;
        match status {
            200 => {}
            404 => return Err(NetError::NotFound),
            n => return Err(NetError::Status(n)),
        }
        let mut out = Vec::new();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let mut n = 0u32;
            WinHttpReadData(request.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n)
                .map_err(offline)?;
            if n == 0 {
                return Ok(out);
            }
            out.extend_from_slice(&buf[..n as usize]);
            if out.len() as u64 > limit {
                return Err(NetError::TooBig);
            }
            if !progress(out.len() as u64) {
                return Err(NetError::Stopped);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_and_this_pc_itself() {
        let a = parse("https://api.github.com/repos/x/y?z=1").unwrap();
        assert!(a.secure && a.port == 443 && a.host == "api.github.com");
        assert_eq!(a.path, "/repos/x/y?z=1");
        let local = parse("http://127.0.0.1:8123/latest");
        assert!(local.is_some_and(|a| !a.secure && a.port == 8123 && a.host == "127.0.0.1"));
        for bad in [
            "http://example.com/x",
            "http://127.0.0.1.example.com/x",
            "ftp://example.com/x",
            "https://user@example.com/x",
            "https://example.com",
            "https:///x",
            "https://example.com/a b",
        ] {
            assert!(parse(bad).is_none(), "{bad}");
        }
    }
}
