//! The update feed, fetched by us instead of velopack's `HttpSource`: that one
//! adds `?localVersion=..&id=..&stagingId=..` to the feed request, and the last
//! is a random id kept for this install. We send nothing but the file asked
//! for. Velopack still checks each package against the hashes in the feed.

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::{Arc, mpsc::Sender};
use std::time::Duration;
use velopack::sources::UpdateSource;
use velopack::{Error, VelopackAsset, VelopackAssetFeed, bundle::Manifest};

const CONNECT: Duration = Duration::from_secs(10);
/// Longest silence in the middle of an answer.
const STALL: Duration = Duration::from_secs(20);
/// The whole feed request. A download has no overall limit.
const FEED: Duration = Duration::from_secs(20);
const USER_AGENT: &str = "Browser Picker";

#[derive(Clone)]
pub struct Feed {
    base: String,
}

impl Feed {
    pub fn new(base: &str) -> Feed {
        Feed { base: base.trim_end_matches('/').to_owned() }
    }

    fn get(&self, file: &str, overall: Option<Duration>) -> Result<ureq::Response, Error> {
        // A plain file name beside the feed: no other host, path or query.
        let plain = |c: char| c.is_ascii_alphanumeric() || "._-+".contains(c);
        if file.is_empty() || file.starts_with('.') || !file.chars().all(plain) {
            return Err(Error::Other(format!("odd file name in the feed: {file:?}")));
        }
        // Only the local server of the tests is not https.
        let secure = self.base.starts_with("https:");
        let tls = native_tls::TlsConnector::new().map_err(|e| Error::Other(e.to_string()))?;
        let agent = ureq::AgentBuilder::new()
            .tls_connector(Arc::new(tls))
            .https_only(secure)
            .try_proxy_from_env(secure)
            .user_agent(USER_AGENT)
            .timeout_connect(CONNECT)
            .timeout_read(STALL)
            .timeout_write(STALL)
            .build();
        let mut request = agent.get(&format!("{}/{file}", self.base));
        if let Some(limit) = overall {
            request = request.timeout(limit);
        }
        request.call().map_err(|e| Error::Other(e.to_string()))
    }
}

impl UpdateSource for Feed {
    fn get_release_feed(&self, channel: &str, _app: &Manifest, _staged_user_id: &str) -> Result<VelopackAssetFeed, Error> {
        let text = self.get(&format!("releases.{channel}.json"), Some(FEED))?.into_string()?;
        Ok(serde_json::from_str(&text)?)
    }

    fn download_release_entry(&self, asset: &VelopackAsset, local_file: &Path, progress: Option<Sender<i16>>) -> Result<(), Error> {
        let response = self.get(&asset.FileName, None)?;
        let total: Option<u64> = response.header("Content-Length").and_then(|v| v.parse().ok());
        let mut body = response.into_reader();
        let mut file = File::create(local_file)?;
        let mut buffer = vec![0; 64 * 1024];
        let (mut done, mut shown) = (0u64, 0);
        loop {
            let n = match body.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.into()),
            };
            file.write_all(&buffer[..n])?;
            done += n as u64;
            if let (Some(progress), Some(total)) = (&progress, total.filter(|t| *t > 0)) {
                let percent = (done * 100 / total).min(100) as i16;
                if percent > shown {
                    shown = percent;
                    let _ = progress.send(shown);
                }
            }
        }
        if total.is_some_and(|total| done < total) {
            return Err(Error::Other("the download stopped part-way".into()));
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use browser_picker_core::store::TestDir;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::sync::Mutex;
    use velopack::locator::VelopackLocatorConfig;
    use velopack::{UpdateCheck, UpdateManager};

    pub(crate) const PACKAGE: &[u8] = b"not really a package";
    pub(crate) const SHA1: &str = "d447ff8899d7c133dfc844e393eb468b65cc54e8";
    pub(crate) const SHA256: &str = "ad25bc0f144b930b9468833a0c80eaf41212e76ec10e170d7a7e16b6acff4078";
    pub(crate) const NAME: &str = "BrowserPicker-9.0.0-full.nupkg";

    /// A local feed that keeps every request, line by line.
    pub(crate) fn serve(sha1: &str, sha256: &str) -> (String, Arc<Mutex<Vec<Vec<String>>>>) {
        let feed = format!(
            r#"{{"Assets":[{{"PackageId":"BrowserPicker","Version":"9.0.0","Type":"Full","FileName":"{NAME}","SHA1":"{sha1}","SHA256":"{sha256}","Size":{}}}]}}"#,
            PACKAGE.len()
        );
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}/browser-picker/updates", listener.local_addr().unwrap().port());
        let seen: Arc<Mutex<Vec<Vec<String>>>> = Arc::default();
        let kept = seen.clone();
        std::thread::spawn(move || {
            for connection in listener.incoming() {
                let mut connection = connection.unwrap();
                let request: Vec<String> = BufReader::new(&connection)
                    .lines()
                    .map(Result::unwrap)
                    .take_while(|l| !l.is_empty())
                    .collect();
                let body = if request[0].contains(".json") { feed.as_bytes() } else { PACKAGE };
                kept.lock().unwrap().push(request);
                let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                connection.write_all(head.as_bytes()).unwrap();
                connection.write_all(body).unwrap();
            }
        });
        (base, seen)
    }

    /// Velopack's own manager over a pretend install of 0.2.0.
    pub(crate) fn installed(dir: &TestDir, base: &str) -> UpdateManager {
        dir.file("current/sq.version", r#"<?xml version="1.0" encoding="utf-8"?><package><metadata><id>BrowserPicker</id><version>0.2.0</version><channel>win</channel><mainExe>browser_picker.exe</mainExe></metadata></package>"#);
        dir.file("Update.exe", "");
        dir.file("packages/x", "");
        let locator = VelopackLocatorConfig {
            RootAppDir: dir.0.clone(),
            UpdateExePath: dir.0.join("Update.exe"),
            PackagesDir: dir.0.join("packages"),
            ManifestPath: dir.0.join("current/sq.version"),
            CurrentBinaryDir: dir.0.join("current"),
            IsPortable: true,
        };
        UpdateManager::new(Feed::new(base), None, Some(locator)).unwrap()
    }

    #[test]
    fn check_and_download_send_no_identifier() {
        let (base, seen) = serve(SHA1, SHA256);
        let dir = TestDir::new("feed");
        let um = installed(&dir, &base);
        let UpdateCheck::UpdateAvailable(update) = um.check_for_updates().unwrap() else {
            panic!("no update found");
        };
        um.download_updates(&update, None).unwrap();
        assert_eq!(std::fs::read(dir.0.join("packages").join(NAME)).unwrap(), PACKAGE);

        let host = format!("Host: {}", base.split('/').nth(2).unwrap());
        let seen = seen.lock().unwrap().clone();
        let want = |file: &str| {
            vec![
                format!("GET /browser-picker/updates/{file} HTTP/1.1"),
                host.clone(),
                "User-Agent: Browser Picker".to_owned(),
                "Accept: */*".to_owned(),
            ]
        };
        assert_eq!(seen, [want("releases.win.json"), want(NAME)]);
    }

    #[test]
    fn velopack_still_refuses_a_wrong_hash() {
        let (base, _) = serve(&"0".repeat(40), &"0".repeat(64));
        let dir = TestDir::new("feed-hash");
        let um = installed(&dir, &base);
        let UpdateCheck::UpdateAvailable(update) = um.check_for_updates().unwrap() else {
            panic!("no update found");
        };
        assert!(matches!(um.download_updates(&update, None), Err(Error::ChecksumInvalid(..))));
        assert!(!dir.0.join("packages").join(NAME).exists());
    }

    #[test]
    fn only_a_plain_file_beside_the_feed() {
        let feed = Feed::new("https://dl.invalid/updates");
        for name in ["", "..", "a?b=1", "a#b", "../x", "https://other.invalid/x", "a\\b", "a b"] {
            let error = feed.get(name, None).err().unwrap().to_string();
            assert!(error.starts_with("odd file name"), "{name}: {error}");
        }
    }
}
