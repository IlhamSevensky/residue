//! Fetches a file over HTTPS with Windows' own client, so Windows' certificates and
//! proxy settings count. Only used to look for and download new versions of Residue.
//!
//! What comes back is installed as administrator, and any program of the person can change
//! their proxy and add certificates that count for them alone. So each server also has to
//! prove who it is with the certificates that only administrators can add.

use residue_core::channel::Channel;
use residue_quarantine::OpError;
use windows::core::PCWSTR;
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::*;

use crate::wide;

/// Why nothing came back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetError {
    /// The page isn't there; for the newest release: there is none yet.
    NotFound,
    Offline,
    /// The server has no certificate that counts for everyone on this PC.
    NotTrusted,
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
            NetError::NotTrusted => {
                "Residue couldn't make sure that the answer comes from GitHub. A program or your network may be reading your connection.".into()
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

/// Whether a test may ask this PC itself, without a certificate.
fn takes_this_pc() -> bool {
    cfg!(debug_assertions) && Channel::current() == Channel::Staging
}

/// Only HTTPS. Debug builds also take this PC itself, for tests.
fn parse(url: &str) -> Option<Address<'_>> {
    let (secure, rest) = match url.strip_prefix("https://") {
        Some(r) => (true, r),
        None => (
            false,
            url.strip_prefix("http://127.0.0.1:").map(|_| &url[7..])?,
        ),
    };
    if !secure && !takes_this_pc() {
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

/// How often a server may send us on.
const MOST_STEPS: usize = 5;

/// The whole answer, up to `limit` bytes. `progress` gets the bytes so far and
/// returns false to stop.
pub fn get(
    url: &str,
    accept: &str,
    limit: u64,
    progress: &dyn Fn(u64) -> bool,
) -> Result<Vec<u8>, NetError> {
    let mut url = url.to_string();
    // Windows would follow by itself, and then nobody sees who sent us on.
    for _ in 0..MOST_STEPS {
        match ask(&url, accept, limit, progress)? {
            Answer::Whole(bytes) => return Ok(bytes),
            Answer::Elsewhere(next) if next.starts_with("https://") => url = next,
            Answer::Elsewhere(_) => break,
        }
    }
    Err(NetError::Offline)
}

enum Answer {
    Whole(Vec<u8>),
    Elsewhere(String),
}

fn offline(_: windows::core::Error) -> NetError {
    NetError::Offline
}

fn ask(
    url: &str,
    accept: &str,
    limit: u64,
    progress: &dyn Fn(u64) -> bool,
) -> Result<Answer, NetError> {
    let at = parse(url).ok_or(NetError::Offline)?;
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
        let never = WINHTTP_DISABLE_REDIRECTS.to_ne_bytes();
        WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(&never),
        )
        .map_err(offline)?;
        // A server that asks who the person is gets no answer.
        let nothing = WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH.to_ne_bytes();
        WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_AUTOLOGON_POLICY,
            Some(&nothing),
        )
        .map_err(offline)?;
        WinHttpSendRequest(request.0, Some(&headers), None, 0, 0, 0).map_err(offline)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(offline)?;
        if at.secure && !is_trusted_by_everyone(&request, &host) {
            return Err(NetError::NotTrusted);
        }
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
            301 | 302 | 303 | 307 | 308 => return Ok(Answer::Elsewhere(sent_to(&request)?)),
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
                return Ok(Answer::Whole(out));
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

/// Where the server says that the file is.
fn sent_to(request: &Net) -> Result<String, NetError> {
    let mut buf = vec![0u16; 8192];
    let mut len = (buf.len() * 2) as u32;
    // SAFETY: a live request, and a buffer with its size in bytes.
    unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_LOCATION,
            PCWSTR::null(),
            Some(buf.as_mut_ptr().cast()),
            &mut len,
            std::ptr::null_mut(),
        )
    }
    .map_err(offline)?;
    Ok(crate::from_wide(&buf))
}

/// Whether the server's certificate leads to one that counts for everyone on this PC, and
/// is for this very name. `host` ends with a zero.
fn is_trusted_by_everyone(request: &Net, host: &[u16]) -> bool {
    /// `HCCE_LOCAL_MACHINE`: only certificates that administrators added.
    const FOR_EVERYONE: HCERTCHAINENGINE = HCERTCHAINENGINE(std::ptr::without_provenance_mut(1));
    let mut cert: *const CERT_CONTEXT = std::ptr::null();
    let mut len = size_of::<*const CERT_CONTEXT>() as u32;
    let mut chain: *mut CERT_CHAIN_CONTEXT = std::ptr::null_mut();
    let mut use_for = [szOID_PKIX_KP_SERVER_AUTH.0.cast_mut()].map(windows::core::PSTR);
    let mut wanted = CERT_CHAIN_PARA {
        cbSize: size_of::<CERT_CHAIN_PARA>() as u32,
        ..Default::default()
    };
    wanted.RequestedUsage.dwType = USAGE_MATCH_TYPE_AND;
    wanted.RequestedUsage.Usage.cUsageIdentifier = 1;
    wanted.RequestedUsage.Usage.rgpszUsageIdentifier = use_for.as_mut_ptr();
    // SAFETY: a live request. Windows gives us a certificate and a chain, which are freed
    // once after their last use; every structure knows its size and outlives its call.
    unsafe {
        let asked = WinHttpQueryOption(
            request.0,
            WINHTTP_OPTION_SERVER_CERT_CONTEXT,
            Some((&raw mut cert).cast()),
            &mut len,
        );
        if asked.is_err() || cert.is_null() {
            return false;
        }
        let made = CertGetCertificateChain(
            Some(FOR_EVERYONE),
            cert,
            None,
            Some((*cert).hCertStore),
            &wanted,
            0,
            None,
            &mut chain,
        );
        let mut good = false;
        if made.is_ok() && !chain.is_null() {
            let mut server = HTTPSPolicyCallbackData::default();
            server.Anonymous.cbSize = size_of::<HTTPSPolicyCallbackData>() as u32;
            server.dwAuthType = AUTHTYPE_SERVER;
            server.pwszServerName = windows::core::PWSTR(host.as_ptr().cast_mut());
            let policy = CERT_CHAIN_POLICY_PARA {
                cbSize: size_of::<CERT_CHAIN_POLICY_PARA>() as u32,
                pvExtraPolicyPara: (&raw mut server).cast(),
                ..Default::default()
            };
            let mut status = CERT_CHAIN_POLICY_STATUS {
                cbSize: size_of::<CERT_CHAIN_POLICY_STATUS>() as u32,
                ..Default::default()
            };
            good = CertVerifyCertificateChainPolicy(
                CERT_CHAIN_POLICY_SSL,
                chain,
                &policy,
                &mut status,
            )
            .as_bool()
                && status.dwError == 0;
            CertFreeCertificateChain(chain);
        }
        let _ = CertFreeCertificateContext(Some(cert));
        good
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
        let is_local = local.is_some_and(|a| !a.secure && a.port == 8123 && a.host == "127.0.0.1");
        assert_eq!(is_local, takes_this_pc());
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
