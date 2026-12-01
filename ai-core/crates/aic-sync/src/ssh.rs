//! Remote folder tree reached through an SSH-like transport (timeline B3).
//!
//! Used when the digital-library mirror lives on another host (the DGX) and the indexer runs locally:
//! * listing  = one `find … -printf` call (metadata only),
//! * fetching = **one** `tar -cf -` stream for the whole batch (a single connection, sequential —
//!   suits a slow VPN link); files are handed to the caller as they arrive.
//!
//! The transport is any command that runs a remote shell command given as its last argument and pipes
//! stdin/stdout: `ssh -o BatchMode=yes user@host` or `python fe-agent/ops/thuvienso/dgx_exec.py`.

use std::{
    collections::HashSet,
    io::{Read, Write},
    process::{Command, Stdio},
};

use aic_core::{AicError, AicResult};

use crate::{smb::Listing, source::RemoteFile};

pub struct SshSource {
    /// Program + args; the remote command is appended as the last argument.
    pub transport: Vec<String>,
    /// Absolute folder on the remote host.
    pub root: String,
}

/// Single-quote for a POSIX shell.
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

impl SshSource {
    pub fn new(transport: Vec<String>, root: impl Into<String>) -> AicResult<Self> {
        if transport.is_empty() {
            return Err(AicError::Config("ssh transport command is empty".into()));
        }
        Ok(Self { transport, root: root.into() })
    }

    fn command(&self, remote: &str) -> Command {
        let mut c = Command::new(&self.transport[0]);
        c.args(&self.transport[1..]).arg(remote);
        c
    }

    fn run(&self, remote: &str) -> AicResult<Vec<u8>> {
        let out = self.command(remote).stdin(Stdio::null()).output().map_err(|e| AicError::Storage(format!("transport: {e}")))?;
        if !out.status.success() {
            return Err(AicError::Storage(format!(
                "remote command failed ({}): {}",
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            )));
        }
        Ok(out.stdout)
    }

    /// List regular files under `root` (relative `/` paths), skipping in-flight `*.part` files.
    pub fn walk(&self) -> AicResult<Listing> {
        let remote = format!("cd {} && find . -type f ! -name '*.part' -printf '%P\\0%s\\0%T@\\0'", shell_quote(&self.root));
        Ok(parse_find_output(&self.run(&remote)?))
    }

    /// Contents of a remote file, `None` if it does not exist.
    pub fn read_optional(&self, path: &str) -> AicResult<Option<Vec<u8>>> {
        let q = shell_quote(path);
        let out = self.run(&format!("if [ -f {q} ]; then printf 1; cat {q}; else printf 0; fi"))?;
        Ok(match out.split_first() {
            Some((b'1', rest)) => Some(rest.to_vec()),
            _ => None,
        })
    }

    /// Stream `paths` (relative to root) through one `tar` pipe. `on_file` gets each regular file as it
    /// arrives and returns `false` to stop early. Files missing on the remote side are simply not delivered.
    pub fn stream_files(&self, paths: &[String], mut on_file: impl FnMut(String, Vec<u8>) -> bool) -> AicResult<()> {
        let remote = format!("cd {} && tar --null --ignore-failed-read -T - -cf - 2>/dev/null", shell_quote(&self.root));
        let mut child = self
            .command(&remote)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| AicError::Storage(format!("transport: {e}")))?;

        let mut stdin = child.stdin.take().expect("piped stdin");
        let list: Vec<u8> = paths.iter().flat_map(|p| p.as_bytes().iter().copied().chain(std::iter::once(0))).collect();
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(&list);
            // dropping stdin closes it ⇒ tar starts
        });

        let stdout = child.stdout.take().expect("piped stdout");
        let mut archive = tar::Archive::new(stdout);
        let mut stopped = false;
        let entries = archive.entries().map_err(|e| AicError::Storage(format!("tar stream: {e}")))?;
        for entry in entries {
            let mut entry = entry.map_err(|e| AicError::Storage(format!("tar stream: {e}")))?;
            if !entry.header().entry_type().is_file() {
                continue;
            }
            let path = String::from_utf8_lossy(&entry.path_bytes()).trim_start_matches("./").to_string();
            let mut buf = Vec::with_capacity(entry.size() as usize);
            entry.read_to_end(&mut buf).map_err(|e| AicError::Storage(format!("tar read {path}: {e}")))?;
            if !on_file(path, buf) {
                stopped = true;
                break;
            }
        }
        drop(archive);
        if stopped {
            let _ = child.kill();
        }
        let _ = writer.join();
        let _ = child.wait();
        Ok(())
    }
}

fn parse_find_output(out: &[u8]) -> Listing {
    let mut listing = Listing::default();
    let mut dirs = HashSet::new();
    let mut fields = out.split(|b| *b == 0);
    while let (Some(path), Some(size), Some(mtime)) = (fields.next(), fields.next(), fields.next()) {
        if path.is_empty() {
            break;
        }
        let path = String::from_utf8_lossy(path).to_string();
        let size: u64 = String::from_utf8_lossy(size).parse().unwrap_or(0);
        let mtime: u64 = String::from_utf8_lossy(mtime).split('.').next().unwrap_or("0").parse().unwrap_or(0);
        if let Some((dir, _)) = path.rsplit_once('/') {
            let mut d = dir;
            loop {
                if !dirs.insert(d.to_string()) {
                    break;
                }
                match d.rsplit_once('/') {
                    Some((parent, _)) => d = parent,
                    None => break,
                }
            }
        }
        listing.files.push(RemoteFile { path, size, etag: format!("{size}-{mtime}") });
    }
    listing.files.sort_by(|a, b| a.path.cmp(&b.path));
    listing.directories = dirs.len();
    listing
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_find_printf_output() {
        let out = b"A/B/x.pdf\x0012\x001700000000.5\x00y.docx\x003\x001700000001.0000000000\x00";
        let l = parse_find_output(out);
        assert_eq!(l.files.len(), 2);
        assert_eq!(l.files[0], RemoteFile { path: "A/B/x.pdf".into(), size: 12, etag: "12-1700000000".into() });
        assert_eq!(l.files[1].etag, "3-1700000001");
        assert_eq!(l.directories, 2); // A, A/B
    }

    #[test]
    fn quotes_for_posix_shell() {
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
    }
}
