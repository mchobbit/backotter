//! A small rest-server for the tests, which may want a login.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};

fn b64(s: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in s.chunks(3) {
        let n = c
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | (u32::from(b) << (16 - 8 * i)));
        for i in 0..4 {
            if i <= c.len() {
                out.push(char::from(A[((n >> (18 - 6 * i)) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// A rest-server for REPO under `/m/`, read and written (not appended
/// only, nothing private: a test's); every request needs
/// AUTH (`user:password`) when given; `/gone/...` answers 404 and
/// `/locked/...` 401.
pub(crate) fn rest_server(repo: PathBuf, auth: Option<String>) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let want = auth.map(|a| format!("Basic {}", b64(a.as_bytes())));
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let _ = serve(s, &repo, want.as_deref());
        }
    });
    port
}

fn serve(s: TcpStream, repo: &Path, want: Option<&str>) -> std::io::Result<()> {
    let mut r = BufReader::new(s.try_clone()?);
    let mut line = String::new();
    r.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let (mut auth, mut range, mut len, mut chunked) = (None, None, 0usize, false);
    loop {
        let mut h = String::new();
        if r.read_line(&mut h)? == 0 || h.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = h.trim().split_once(": ") {
            match k.to_ascii_lowercase().as_str() {
                "authorization" => auth = Some(v.to_string()),
                "range" => range = Some(v.to_string()),
                "content-length" => len = v.trim().parse().unwrap_or(0),
                "transfer-encoding" => chunked = v.trim().eq_ignore_ascii_case("chunked"),
                _ => {}
            }
        }
    }
    let mut sent = vec![0u8; len];
    r.read_exact(&mut sent)?;
    // (A body of no said length: rustic's uploads.)
    while chunked {
        let mut h = String::new();
        r.read_line(&mut h)?;
        let n = usize::from_str_radix(h.trim(), 16).map_err(std::io::Error::other)?;
        let mut part = vec![0u8; n + 2];
        r.read_exact(&mut part)?;
        sent.extend_from_slice(&part[..n]);
        chunked = n > 0;
    }
    let mut w = s;
    let mut reply = |code: &str, body: &[u8]| -> std::io::Result<()> {
        write!(
            w,
            "HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )?;
        if method != "HEAD" {
            w.write_all(body)?;
        }
        w.flush()
    };
    if path.starts_with("/locked/") || want.is_some_and(|x| auth.as_deref() != Some(x)) {
        return reply("401 Unauthorized", b"");
    }
    let Some(rel) = path.strip_prefix("/m/") else {
        return reply("404 Not Found", b"");
    };
    if rel == "?create=true" {
        std::fs::create_dir_all(repo)?;
        return reply("200 OK", b"");
    }
    // data/ID is data/XX/ID on disk.
    let on_disk = match rel.strip_prefix("data/") {
        Some(id) if !id.is_empty() => repo.join("data").join(&id[..2.min(id.len())]).join(id),
        _ => repo.join(rel.trim_end_matches('/')),
    };
    if method == "POST" {
        std::fs::create_dir_all(on_disk.parent().unwrap_or(repo))?;
        if let Err(e) = std::fs::write(&on_disk, &sent) {
            // (As rest-server does with a full disk.)
            std::fs::remove_file(&on_disk)?;
            if e.kind() == std::io::ErrorKind::StorageFull {
                return reply("507 Insufficient Storage", b"");
            }
            return Err(e);
        }
        return reply("200 OK", b"");
    }
    if method == "DELETE" {
        std::fs::remove_file(&on_disk)?;
        return reply("200 OK", b"");
    }
    let p = repo.join(rel.trim_end_matches('/'));
    if rel.ends_with('/') {
        // A type's listing, rest-server's v2 (data/'s subfolders flat).
        let mut items = Vec::new();
        let mut todo = vec![p];
        while let Some(d) = todo.pop() {
            let Ok(rd) = std::fs::read_dir(&d) else {
                continue;
            };
            for e in rd.flatten() {
                let m = e.metadata()?;
                if m.is_dir() {
                    todo.push(e.path());
                } else {
                    items.push(format!(
                        r#"{{"name":"{}","size":{}}}"#,
                        e.file_name().to_string_lossy(),
                        m.len()
                    ));
                }
            }
        }
        return reply("200 OK", format!("[{}]", items.join(",")).as_bytes());
    }
    let Ok(mut f) = std::fs::File::open(&on_disk) else {
        return reply("404 Not Found", b"");
    };
    let mut body = Vec::new();
    f.read_to_end(&mut body)?;
    if let Some((a, b)) = range
        .as_deref()
        .and_then(|r| r.strip_prefix("bytes="))
        .and_then(|r| r.split_once('-'))
    {
        let a: usize = a.parse().unwrap_or(0);
        let b: usize = b.parse().unwrap_or(body.len().saturating_sub(1));
        let part = body
            .get(a..=b.min(body.len().saturating_sub(1)))
            .unwrap_or(&[])
            .to_vec();
        return reply("206 Partial Content", &part);
    }
    reply("200 OK", &body)
}
