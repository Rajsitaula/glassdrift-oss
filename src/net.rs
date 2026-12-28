use crate::wide;
use std::ffi::c_void;
use windows::Win32::Networking::WinHttp::*;
use windows::core::{PCWSTR, w};

struct Internet(*mut c_void);
impl Drop for Internet {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

fn handle(value: *mut c_void) -> Result<Internet, String> {
    if value.is_null() {
        Err("Could not connect to the server.".into())
    } else {
        Ok(Internet(value))
    }
}

pub fn get(url: &str) -> Result<Vec<u8>, String> {
    let (status, body) = get_response(url, None)?;
    if !(200..=299).contains(&status) {
        return Err(format!("The server returned HTTP {status}."));
    }
    Ok(body)
}

const DEFAULT_MAX_BYTES: usize = 4 * 1024 * 1024;

pub fn get_response(url: &str, header: Option<&str>) -> Result<(u32, Vec<u8>), String> {
    request_response(
        w!("GET"),
        url,
        header,
        None,
        DEFAULT_MAX_BYTES,
        header.is_some(),
        7000,
    )
}

/// HTTPS GET that never follows redirects (for URLs carrying a query-parameter key).
pub fn get_response_no_redirect(url: &str, max_bytes: usize) -> Result<(u32, Vec<u8>), String> {
    request_response(w!("GET"), url, None, None, max_bytes, true, 10_000)
}

/// HTTPS GET with a custom byte cap and receive timeout (for validated media downloads).
pub fn get_bytes_limited(url: &str, max_bytes: usize) -> Result<(u32, Vec<u8>), String> {
    request_response(w!("GET"), url, None, None, max_bytes, false, 20_000)
}

pub fn post_json_response(
    url: &str,
    header: Option<&str>,
    body: &[u8],
) -> Result<(u32, Vec<u8>), String> {
    request_response(
        w!("POST"),
        url,
        header,
        Some(body),
        DEFAULT_MAX_BYTES,
        header.is_some(),
        7000,
    )
}

fn request_response(
    method: PCWSTR,
    url: &str,
    header: Option<&str>,
    payload: Option<&[u8]>,
    max_bytes: usize,
    block_redirects: bool,
    receive_timeout_ms: i32,
) -> Result<(u32, Vec<u8>), String> {
    let rest = url
        .strip_prefix("https://")
        .ok_or("Use an HTTPS address.")?;
    let (host, path) = rest
        .split_once('/')
        .ok_or("The address needs a host and a path.")?;
    if host.is_empty()
        || !host
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-".contains(&c))
    {
        return Err("The address has an invalid host.".into());
    }
    let host = wide(host);
    let path = wide(&format!("/{path}"));
    crate::perf::record_net_fetch();
    unsafe {
        let session = handle(WinHttpOpen(
            w!("GlassDrift"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 5000, 5000, 5000, receive_timeout_ms)
            .map_err(|_| "Could not configure the connection.")?;
        let connection = handle(WinHttpConnect(session.0, PCWSTR(host.as_ptr()), 443, 0))?;
        let request = handle(WinHttpOpenRequest(
            connection.0,
            method,
            PCWSTR(path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let policy = redirect_policy(block_redirects).to_ne_bytes();
        WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(&policy),
        )
        .map_err(|_| "Could not configure request security.")?;
        if let Some(header) = header {
            let header: Vec<_> = header.encode_utf16().collect();
            WinHttpAddRequestHeaders(request.0, &header, WINHTTP_ADDREQ_FLAG_ADD)
                .map_err(|_| "Could not set the API credential.")?;
        }
        if payload.is_some() {
            let content_type: Vec<_> = "Content-Type: application/json".encode_utf16().collect();
            WinHttpAddRequestHeaders(request.0, &content_type, WINHTTP_ADDREQ_FLAG_ADD)
                .map_err(|_| "Could not set request headers.")?;
        }
        let (ptr, len) = match payload {
            Some(bytes) => {
                let len =
                    u32::try_from(bytes.len()).map_err(|_| "The request payload is too large.")?;
                (Some(bytes.as_ptr().cast()), len)
            }
            None => (None, 0),
        };
        WinHttpSendRequest(request.0, None, ptr, len, len, 0)
            .map_err(|_| "Could not send the request.")?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())
            .map_err(|_| "The server did not respond.")?;
        let mut status = 0u32;
        let mut size = size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut size,
            std::ptr::null_mut(),
        )
        .map_err(|_| "Could not read the HTTP status.")?;
        let mut body = Vec::new();
        let mut buffer = [0u8; 16384];
        loop {
            let mut read = 0;
            WinHttpReadData(
                request.0,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut read,
            )
            .map_err(|_| "Could not read the response.")?;
            if read == 0 {
                return Ok((status, body));
            }
            if body.len() + read as usize > max_bytes {
                let mb = max_bytes.div_ceil(1024 * 1024);
                return Err(format!("The response exceeds the {mb} MB limit."));
            }
            body.extend_from_slice(&buffer[..read as usize]);
        }
    }
}

fn redirect_policy(authenticated: bool) -> u32 {
    if authenticated {
        WINHTTP_OPTION_REDIRECT_POLICY_NEVER
    } else {
        WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP
    }
}

pub fn query(value: &str) -> String {
    value
        .bytes()
        .map(|c| {
            if c.is_ascii_alphanumeric() || b"-_.~".contains(&c) {
                (c as char).to_string()
            } else {
                format!("%{c:02X}")
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_validation_rejects_unsafe_inputs_without_echoing_secrets() {
        let secret = "tok_secret_value_123";
        let header = format!("Authorization: Bearer {secret}");

        for (url, expected) in [
            (
                format!("http://example.com/feed?token={secret}"),
                "Use an HTTPS address.",
            ),
            (
                "https://example.com".to_string(),
                "The address needs a host and a path.",
            ),
            (
                format!("https://user:{secret}@example.com/feed"),
                "The address has an invalid host.",
            ),
            (
                "https:///feed".to_string(),
                "The address has an invalid host.",
            ),
        ] {
            let err = get_response(&url, Some(&header)).unwrap_err();
            assert_eq!(err, expected);
            assert!(!err.contains(secret));
        }
    }

    #[test]
    fn query_percent_encodes_reserved_bytes() {
        assert_eq!(query("abc-_.~123"), "abc-_.~123");
        assert_eq!(query("a b/c?d&e=f"), "a%20b%2Fc%3Fd%26e%3Df");
    }

    #[test]
    fn redirect_policy_blocks_all_authenticated_and_https_downgrades() {
        assert_eq!(redirect_policy(true), WINHTTP_OPTION_REDIRECT_POLICY_NEVER);
        assert_eq!(
            redirect_policy(false),
            WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP
        );
        assert_eq!(
            WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP,
            WINHTTP_OPTION_REDIRECT_POLICY_DEFAULT
        );
    }
}
