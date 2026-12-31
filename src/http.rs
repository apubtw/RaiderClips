use windows::Win32::Networking::WinHttp::{
    INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_REDIRECT_POLICY,
    WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle,
    WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData,
    WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption,
};
use windows::core::{HSTRING, PCWSTR};

pub fn get(url: &str, accept: &str) -> Result<(u16, Vec<u8>), String> {
    let (host, path) = split_https(url)?;
    unsafe {
        let session = WinHttpOpen(
            windows::core::w!("RaiderClips"),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return Err("No se pudo abrir la conexión.".into());
        }
        let result = request(session, &host, &path, accept);
        let _ = WinHttpCloseHandle(session);
        result
    }
}

unsafe fn request(session: *mut core::ffi::c_void, host: &str, path: &str, accept: &str) -> Result<(u16, Vec<u8>), String> {
    unsafe {
        let connect = WinHttpConnect(session, &HSTRING::from(host), INTERNET_DEFAULT_HTTPS_PORT, 0);
        if connect.is_null() {
            return Err("No se pudo conectar al repo.".into());
        }
        let request = WinHttpOpenRequest(
            connect,
            windows::core::w!("GET"),
            &HSTRING::from(path),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if request.is_null() {
            let _ = WinHttpCloseHandle(connect);
            return Err("No se pudo armar la consulta.".into());
        }
        let policy = WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS.to_le_bytes();
        let _ = WinHttpSetOption(Some(request), WINHTTP_OPTION_REDIRECT_POLICY, Some(&policy));
        let headers = format!("Accept: {accept}\r\nUser-Agent: RaiderClips\r\n");
        let wide: Vec<u16> = headers.encode_utf16().collect();
        let sent = WinHttpSendRequest(request, Some(&wide), None, 0, 0, 0);
        let received = sent.and_then(|_| WinHttpReceiveResponse(request, std::ptr::null_mut()));
        let outcome = received.and_then(|_| read_response(request));
        let _ = WinHttpCloseHandle(request);
        let _ = WinHttpCloseHandle(connect);
        outcome.map_err(|e| e.to_string())
    }
}

unsafe fn read_response(request: *mut core::ffi::c_void) -> windows::core::Result<(u16, Vec<u8>)> {
    unsafe {
        let mut status = 0u32;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut status_len,
            std::ptr::null_mut(),
        )?;
        let mut body = Vec::new();
        loop {
            let mut available = 0u32;
            WinHttpQueryDataAvailable(request, &mut available)?;
            if available == 0 {
                break;
            }
            let start = body.len();
            body.resize(start + available as usize, 0);
            let mut read = 0u32;
            WinHttpReadData(request, body[start..].as_mut_ptr().cast(), available, &mut read)?;
            body.truncate(start + read as usize);
            if read == 0 {
                break;
            }
        }
        Ok((status as u16, body))
    }
}

fn split_https(url: &str) -> Result<(String, String), String> {
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| "La consulta al repo tiene que ser HTTPS.".to_string())?;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    if host.is_empty() {
        return Err("Falta el host del repo.".into());
    }
    Ok((host.to_string(), format!("/{path}")))
}
