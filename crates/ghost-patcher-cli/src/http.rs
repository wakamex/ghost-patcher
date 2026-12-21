use anyhow::{anyhow, Context, Result};
use std::fs;
use std::path::{Path, PathBuf};

/// Loads bytes from a local path, `file://` URL, or `https://` URL (Windows WinHTTP).
/// If `source` is a relative path/filename and `base_source` is provided, resolves it
/// relative to `base_source` (directory for local files, parent URL for https://).
pub fn fetch_bytes(source: &str, base_source: Option<&str>) -> Result<Vec<u8>> {
    let resolved = resolve_reference(source, base_source);
    if let Some(rest) = resolved.strip_prefix("file://") {
        return fs::read(rest).with_context(|| format!("failed reading {rest}"));
    }
    if resolved.starts_with("https://") {
        return fetch_https(&resolved);
    }
    if resolved.starts_with("http://") {
        return Err(anyhow!(
            "Refusing insecure http:// source ({resolved}); use https:// or a local file."
        ));
    }
    fs::read(&resolved).with_context(|| format!("failed reading {resolved}"))
}

pub fn resolve_reference(source: &str, base_source: Option<&str>) -> String {
    if source.starts_with("https://")
        || source.starts_with("http://")
        || source.starts_with("file://")
        || Path::new(source).is_absolute()
    {
        return source.to_string();
    }
    let Some(base) = base_source else {
        return source.to_string();
    };
    if base.starts_with("https://") || base.starts_with("http://") {
        if let Some((prefix, _)) = base.rsplit_once('/') {
            return format!("{prefix}/{source}");
        }
    }
    let base_path = PathBuf::from(base.strip_prefix("file://").unwrap_or(base));
    let parent = base_path.parent().unwrap_or_else(|| Path::new("."));
    parent.join(source).to_string_lossy().into_owned()
}

#[cfg(not(windows))]
fn fetch_https(url: &str) -> Result<Vec<u8>> {
    Err(anyhow!(
        "HTTPS fetch ({url}) is built with native Windows WinHTTP; pass a local --manifest path on Linux."
    ))
}

#[cfg(windows)]
fn fetch_https(url: &str) -> Result<Vec<u8>> {
    use anyhow::bail;
    use std::ffi::c_void;
    use windows_sys::Win32::Networking::WinHttp::{
        WinHttpCloseHandle, WinHttpConnect, WinHttpCrackUrl, WinHttpOpen, WinHttpOpenRequest,
        WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
        WinHttpSendRequest, URL_COMPONENTS, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    };

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    let wide_url = to_wide(url);
    let mut host_buf = vec![0u16; 256];
    let mut path_buf = vec![0u16; 2048];
    let mut comps: URL_COMPONENTS = unsafe { std::mem::zeroed() };
    comps.dwStructSize = std::mem::size_of::<URL_COMPONENTS>() as u32;
    comps.lpszHostName = host_buf.as_mut_ptr();
    comps.dwHostNameLength = host_buf.len() as u32;
    comps.lpszUrlPath = path_buf.as_mut_ptr();
    comps.dwUrlPathLength = path_buf.len() as u32;

    let ok = unsafe { WinHttpCrackUrl(wide_url.as_ptr(), 0, 0, &mut comps) };
    if ok == 0 {
        bail!("WinHttpCrackUrl failed for {url}");
    }
    let host_w: Vec<u16> = host_buf[..comps.dwHostNameLength as usize]
        .iter()
        .copied()
        .chain(std::iter::once(0))
        .collect();
    let path_w: Vec<u16> = path_buf[..comps.dwUrlPathLength as usize]
        .iter()
        .copied()
        .chain(std::iter::once(0))
        .collect();

    let ua = to_wide("ghost-patcher/0.1");
    let get = to_wide("GET");

    unsafe {
        let session = WinHttpOpen(
            ua.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        );
        if session.is_null() {
            bail!("WinHttpOpen failed");
        }
        let connect = WinHttpConnect(session, host_w.as_ptr(), comps.nPort, 0);
        if connect.is_null() {
            WinHttpCloseHandle(session);
            bail!("WinHttpConnect failed for {url}");
        }
        let request = WinHttpOpenRequest(
            connect,
            get.as_ptr(),
            path_w.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if request.is_null() {
            WinHttpCloseHandle(connect);
            WinHttpCloseHandle(session);
            bail!("WinHttpOpenRequest failed for {url}");
        }

        let sent = WinHttpSendRequest(request, std::ptr::null(), 0, std::ptr::null(), 0, 0, 0);
        let recv = if sent != 0 {
            WinHttpReceiveResponse(request, std::ptr::null_mut())
        } else {
            0
        };
        if sent == 0 || recv == 0 {
            WinHttpCloseHandle(request);
            WinHttpCloseHandle(connect);
            WinHttpCloseHandle(session);
            bail!("HTTPS request failed for {url}");
        }

        let mut status: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            &mut status as *mut u32 as *mut c_void,
            &mut status_len,
            std::ptr::null_mut(),
        );
        if !(200..300).contains(&status) {
            WinHttpCloseHandle(request);
            WinHttpCloseHandle(connect);
            WinHttpCloseHandle(session);
            bail!("HTTPS GET {url} returned HTTP {status}");
        }

        let mut body = Vec::new();
        loop {
            let mut avail: u32 = 0;
            if WinHttpQueryDataAvailable(request, &mut avail) == 0 || avail == 0 {
                break;
            }
            let mut chunk = vec![0u8; avail as usize];
            let mut read: u32 = 0;
            if WinHttpReadData(
                request,
                chunk.as_mut_ptr() as *mut c_void,
                avail,
                &mut read,
            ) == 0
                || read == 0
            {
                break;
            }
            body.extend_from_slice(&chunk[..read as usize]);
        }

        WinHttpCloseHandle(request);
        WinHttpCloseHandle(connect);
        WinHttpCloseHandle(session);
        Ok(body)
    }
}
