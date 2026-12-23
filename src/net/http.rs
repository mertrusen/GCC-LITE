//! Tiny HTTPS client on top of WinHTTP. Proxy settings and certificate checks
//! are left to Windows.

use std::ffi::c_void;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_DECOMPRESSION,
    WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_FLAG_SYSTEMTIME,
    WINHTTP_QUERY_LAST_MODIFIED, WINHTTP_QUERY_STATUS_CODE,
};
use windows_sys::core::w;

use super::date::Date;
use crate::dll::winhttp::*;
use crate::win::{last_error, wide};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetError {
    /// The server could not be reached; Windows error code.
    Offline(u32),
    /// The server answered with an unexpected HTTP status.
    Status(u32),
    /// The answer is too large or not in the expected format.
    BadData,
}

/// What a `HEAD` request tells about a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct File {
    pub size: u32,
    pub modified: Option<Date>,
}

struct Internet(*mut c_void);

impl Internet {
    fn new(h: *mut c_void) -> Result<Internet, NetError> {
        if h.is_null() { Err(NetError::Offline(last_error())) } else { Ok(Internet(h)) }
    }

    fn number(&self, what: u32) -> Option<u32> {
        let (mut v, mut n) = (0u32, 4u32);
        let ok = unsafe {
            WinHttpQueryHeaders(
                self.0,
                what | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                (&raw mut v).cast(),
                &mut n,
                null_mut(),
            )
        };
        (ok != 0).then_some(v)
    }

    fn date(&self, what: u32) -> Option<Date> {
        let mut t: SYSTEMTIME = unsafe { std::mem::zeroed() };
        let mut n = size_of::<SYSTEMTIME>() as u32;
        let ok = unsafe {
            WinHttpQueryHeaders(
                self.0,
                what | WINHTTP_QUERY_FLAG_SYSTEMTIME,
                null(),
                (&raw mut t).cast(),
                &mut n,
                null_mut(),
            )
        };
        if ok == 0 { None } else { Date::new(t.wYear, t.wMonth as u8, t.wDay as u8) }
    }
}

impl Drop for Internet {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// A connection to one server.
pub struct Client {
    connect: Internet,
    // Has to be closed after the connection.
    _session: Internet,
}

impl Client {
    pub fn new(host: &str) -> Result<Client, NetError> {
        unsafe {
            let agent = wide(concat!("GCC-LITE/", env!("CARGO_PKG_VERSION")));
            let session =
                Internet::new(WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0))?;
            WinHttpSetTimeouts(session.0, 8000, 8000, 10_000, 15_000);
            let gzip = 3u32; // gzip and deflate
            WinHttpSetOption(session.0, WINHTTP_OPTION_DECOMPRESSION, (&raw const gzip).cast(), 4);
            let host = wide(host);
            let connect = Internet::new(WinHttpConnect(session.0, host.as_ptr(), 443, 0))?;
            Ok(Client { connect, _session: session })
        }
    }

    fn request(&self, verb: *const u16, path: &str) -> Result<(Internet, u32), NetError> {
        let path = wide(path);
        unsafe {
            let r = Internet::new(WinHttpOpenRequest(
                self.connect.0,
                verb,
                path.as_ptr(),
                null(),
                null(),
                null(),
                WINHTTP_FLAG_SECURE,
            ))?;
            if WinHttpSendRequest(r.0, null(), 0, null(), 0, 0, 0) == 0 || WinHttpReceiveResponse(r.0, null_mut()) == 0
            {
                return Err(NetError::Offline(last_error()));
            }
            let status = r.number(WINHTTP_QUERY_STATUS_CODE).unwrap_or(0);
            Ok((r, status))
        }
    }

    /// Reads a file into memory. An answer larger than `limit` is refused.
    pub fn get(&self, path: &str, limit: usize) -> Result<Vec<u8>, NetError> {
        let (r, status) = self.request(w!("GET"), path)?;
        if status != 200 {
            return Err(NetError::Status(status));
        }
        let mut out = Vec::new();
        let mut buf = [0u8; 16 * 1024];
        loop {
            let mut n = 0u32;
            if unsafe { WinHttpReadData(r.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n) } == 0 {
                return Err(NetError::Offline(last_error()));
            }
            if n == 0 {
                return Ok(out);
            }
            out.extend_from_slice(&buf[..n as usize]);
            if out.len() > limit {
                return Err(NetError::BadData);
            }
        }
    }

    /// Is the file on the server? `None` only for a clear "not found"; the
    /// content is not downloaded.
    pub fn head(&self, path: &str) -> Result<Option<File>, NetError> {
        let (r, status) = self.request(w!("HEAD"), path)?;
        match status {
            200 => Ok(Some(File {
                size: r.number(WINHTTP_QUERY_CONTENT_LENGTH).unwrap_or(0),
                modified: r.date(WINHTTP_QUERY_LAST_MODIFIED),
            })),
            404 => Ok(None),
            s => Err(NetError::Status(s)),
        }
    }
}
