//! Reading the web for the assistant: inspecting a site (copy, brand colors, fonts, logo
//! candidates), importing an image from a URL, and adding Google Fonts to the project.
//!
//! Downloads use the system `curl` (no extra HTTP stack in the app): http(s) only, local and
//! private hosts refused, with time and size limits. Page content is data for the assistant:
//! nothing found on a page is executed or followed beyond the stylesheets it links.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, anyhow, bail};
use motioon_model::media_type;
use motioon_model::{Asset, AssetId, AssetKind};
use regex::Regex;
use url::Url;

/// A desktop browser's user agent: some sites serve bots a different page.
const BROWSER_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 \
(KHTML, like Gecko) Version/17.5 Safari/605.1.15";
/// Google Fonts serves TrueType (instead of WOFF2) to non-browser clients.
const FONT_UA: &str = "motioon";

const MAX_PAGE: u64 = 4 << 20;
const MAX_CSS: u64 = 3 << 20;
const MAX_STYLESHEETS: usize = 8;
const MAX_IMAGE: u64 = 30 << 20;
const MAX_FONT: u64 = 8 << 20;

/// A downloaded resource.
pub struct Fetched {
    /// The final URL after redirects.
    pub url: String,
    pub content_type: String,
    pub body: Vec<u8>,
}

/// Rejects non-http(s) URLs and local / private hosts (the editor's own servers, the LAN).
fn check_url(raw: &str) -> Result<Url> {
    let url = Url::parse(raw.trim()).with_context(|| format!("not a valid URL: {raw}"))?;
    if !matches!(url.scheme(), "http" | "https") {
        bail!("only http and https URLs can be read ({raw})");
    }
    let host = url
        .host()
        .ok_or_else(|| anyhow!("the URL has no host: {raw}"))?;
    let private = match host {
        url::Host::Domain(d) => {
            let d = d.to_ascii_lowercase();
            d == "localhost" || d.ends_with(".localhost") || d.ends_with(".local")
        }
        url::Host::Ipv4(ip) => {
            ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || ip.is_unspecified()
                || ip.is_broadcast()
        }
        url::Host::Ipv6(ip) => {
            ip.is_loopback() || ip.is_unspecified() || (ip.segments()[0] & 0xfe00) == 0xfc00
        }
    };
    if private {
        bail!("local and private network addresses can't be read ({raw})");
    }
    Ok(url)
}

/// Whether an address is on the public internet: not loopback, private, link-local,
/// carrier-grade NAT, documentation, multicast or reserved (IPv4 mapped into IPv6 too).
fn public_address(address: std::net::IpAddr) -> bool {
    match address {
        std::net::IpAddr::V4(ip) => {
            let [a, b, _, _] = ip.octets();
            !ip.is_private()
                && !ip.is_loopback()
                && !ip.is_link_local()
                && !ip.is_documentation()
                && a != 0
                && a < 224
                && !(a == 100 && (64..=127).contains(&b))
        }
        std::net::IpAddr::V6(ip) => ip.to_ipv4_mapped().map_or_else(
            // Only global unicast (2000::/3), and not the documentation range.
            || ip.segments()[0] & 0xe000 == 0x2000 && ip.segments()[..2] != [0x2001, 0xdb8],
            |v4| public_address(v4.into()),
        ),
    }
}

/// Downloads `url` with curl (redirects followed, 25 s limit, at most `max` bytes).
pub fn fetch(url: &str, max: u64, user_agent: &str) -> Result<Fetched> {
    let temp = tempfile::NamedTempFile::new()?;
    let (url, content_type) = download(
        url,
        temp.path(),
        &Limits {
            max,
            seconds: 25.0,
            user_agent,
            cancelled: None,
        },
    )?;
    Ok(Fetched {
        url: url.to_string(),
        content_type,
        body: std::fs::read(temp.path())?,
    })
}

/// A server that answered, with a status other than success.
#[derive(Debug)]
struct HttpStatus {
    url: Url,
    code: u32,
}

impl std::fmt::Display for HttpStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} answered HTTP {}", self.url, self.code)
    }
}

impl std::error::Error for HttpStatus {}

/// Whether a download failed because the server refused what was asked (an HTTP 4xx answer),
/// not because it could not be reached or failed itself.
fn refused(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<HttpStatus>()
        .is_some_and(|s| (400..500).contains(&s.code))
}

/// What a download may take, and how it is stopped.
struct Limits<'a> {
    /// At most this many bytes.
    max: u64,
    /// At most this long, redirects included.
    seconds: f64,
    user_agent: &'a str,
    /// Asked while the download runs; `true` stops it.
    cancelled: Option<&'a dyn Fn() -> bool>,
}

/// Downloads `url` into the file `dest` with curl, streaming (nothing held in memory), and
/// returns the final URL after redirects with its content type.
///
/// Each host, the first and every redirect's, is resolved here and refused unless all its
/// addresses are public; curl is then pinned to those addresses (`--resolve`), so a name that
/// resolves differently a moment later cannot lead it into the local network. For the same
/// reason no proxy is used (`--noproxy *`): a proxy would resolve the name itself.
fn download(url: &str, dest: &Path, limits: &Limits) -> Result<(Url, String)> {
    use std::net::ToSocketAddrs;
    let mut url = check_url(url)?;
    let started = std::time::Instant::now();
    let cancelled = || limits.cancelled.is_some_and(|c| c());
    for _ in 0..=5 {
        if cancelled() {
            bail!("the download of {url} was canceled");
        }
        if !url.username().is_empty() || url.password().is_some() {
            bail!("URLs with embedded credentials cannot be read");
        }
        let host = url.host().context("the URL has no host")?;
        let port = url.port_or_known_default().context("the URL has no port")?;
        let mut command = Command::new("curl");
        // `-q` first: no ~/.curlrc, which could name a proxy or turn the checks off.
        command.arg("-q");
        match host {
            url::Host::Domain(domain) => {
                let addresses: Vec<_> = (domain, port).to_socket_addrs()?.map(|a| a.ip()).collect();
                if addresses.is_empty() || addresses.iter().any(|ip| !public_address(*ip)) {
                    bail!("local and private network addresses can't be read ({domain})");
                }
                let pinned = addresses
                    .iter()
                    .map(|ip| match ip {
                        std::net::IpAddr::V4(ip) => ip.to_string(),
                        std::net::IpAddr::V6(ip) => format!("[{ip}]"),
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                command.args(["--resolve", &format!("{domain}:{port}:{pinned}")]);
            }
            url::Host::Ipv4(ip) if !public_address(ip.into()) => {
                bail!("local and private network addresses can't be read ({ip})");
            }
            url::Host::Ipv6(ip) if !public_address(ip.into()) => {
                bail!("local and private network addresses can't be read ({ip})");
            }
            _ => {}
        }
        let time = limits.seconds - started.elapsed().as_secs_f64();
        if time <= 0.0 {
            bail!(
                "the download of {url} took longer than {} s",
                limits.seconds
            );
        }
        // Redirects are followed here, not by curl, so each one's host is checked and pinned.
        command
            .args([
                "-sS",
                "--noproxy",
                "*",
                "--compressed",
                "--proto",
                "=http,https",
                "--max-time",
                &time.to_string(),
                "--max-filesize",
                &limits.max.to_string(),
                "-A",
                limits.user_agent,
                "-o",
            ])
            .arg(dest)
            .args(["-w", "%{http_code}\n%{content_type}\n%{redirect_url}"])
            .arg(url.as_str());
        let out = match limits.cancelled {
            None => command.output().context("could not run curl")?,
            Some(cancelled) => {
                let mut child = command
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped())
                    .spawn()
                    .context("could not run curl")?;
                // curl can't be asked whether to stop: it is checked on while it runs.
                loop {
                    if cancelled() {
                        let _ = child.kill();
                        let _ = child.wait();
                        bail!("the download of {url} was canceled");
                    }
                    if child.try_wait()?.is_some() {
                        break child.wait_with_output()?;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(30));
                }
            }
        };
        if !out.status.success() {
            bail!(
                "could not download {url}: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        let meta = String::from_utf8_lossy(&out.stdout);
        let mut lines = meta.lines();
        let code: u32 = lines.next().unwrap_or_default().trim().parse().unwrap_or(0);
        let content_type = lines.next().unwrap_or_default().to_ascii_lowercase();
        if (300..400).contains(&code)
            && let Some(next) = lines.next().filter(|s| !s.is_empty())
        {
            url = check_url(url.join(next)?.as_str())?;
            continue;
        }
        if !(200..300).contains(&code) {
            return Err(HttpStatus { url, code }.into());
        }
        if std::fs::metadata(dest)?.len() > limits.max {
            bail!("{url} is larger than {} MB", limits.max >> 20);
        }
        return Ok((url, content_type));
    }
    bail!("{url} redirects more than 5 times");
}

/// Media downloaded for the workspace, staged in a folder of its own that is removed when
/// this is dropped (after the caller has copied the files into the workspace).
pub struct RemoteMedia {
    dir: tempfile::TempDir,
    /// The URL it was downloaded from, after redirects.
    pub source: String,
    /// Each file staged: its path, where it came from (the URL, and the archive entry) and
    /// what it is.
    pub files: Vec<(PathBuf, String, crate::MediaInfo)>,
    /// What was passed over, with why.
    pub skipped: Vec<String>,
}

/// The extension of a media file that can be imported from the web, or none.
fn remote_extension(name: &str) -> Option<&str> {
    let ext = Path::new(name).extension()?.to_str()?;
    media_type::for_ext(ext).map(|_| ext)
}

/// The last segment of a URL's path, as it is (`None` when it is empty).
fn url_file_name(url: &Url) -> Option<&str> {
    url.path_segments()?.next_back().filter(|s| !s.is_empty())
}

/// A name for a file downloaded from `url`: its last segment without the extension, as a
/// slug (`default` when there is none).
fn url_stem(url: &Url, default: &str) -> String {
    let stem = url_file_name(url)
        .map(|name| name.rsplit_once('.').map_or(name, |(stem, _)| stem))
        .filter(|stem| !stem.is_empty());
    slug(stem.unwrap_or(default))
}

/// What a downloaded file is: by its first bytes, else by the `Content-Type` it came with,
/// else by its URL's extension.
fn downloaded_type(
    head: &[u8],
    content_type: &str,
    url: &Url,
) -> Option<&'static media_type::MediaType> {
    media_type::sniff(head)
        .or_else(|| media_type::for_mime(content_type))
        .or_else(|| url_file_name(url).and_then(|name| media_type::for_path(Path::new(name))))
}

/// The file name of an archive entry worth importing: a relative path that stays inside the
/// archive (no `..`, no root), with no glob or control characters (it is given to tar as a
/// pattern), naming a media file. None for anything else.
fn archive_member(name: &str) -> Option<&str> {
    if name.contains(['\\', '*', '?', '[', ']']) || name.chars().any(char::is_control) {
        return None;
    }
    let inside = Path::new(name).components().all(|piece| {
        matches!(
            piece,
            std::path::Component::Normal(_) | std::path::Component::CurDir
        )
    });
    if !inside {
        return None;
    }
    let basename = Path::new(name).file_name()?.to_str()?;
    remote_extension(basename).map(|_| basename)
}

/// Downloads a media file or a ZIP of them for the workspace's media (at most 80 MB), and
/// stages the media in it.
pub fn download_workspace_media(url: &str) -> Result<RemoteMedia> {
    stage_workspace_media(fetch(url, 80 << 20, BROWSER_UA)?)
}

/// Writes `bytes` as `name` into a folder of its own in the staging folder, and keeps it if
/// it is media this app reads.
fn stage_file(media: &mut RemoteMedia, bytes: &[u8], name: &str, source: String) -> Result<()> {
    let dir = media.dir.path().join(media.files.len().to_string());
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(name);
    std::fs::write(&path, bytes)?;
    match crate::probe(&path) {
        Ok(info) => media.files.push((path, source, info)),
        Err(error) => {
            std::fs::remove_file(path)?;
            media.skipped.push(format!("{source}: {error}"));
        }
    }
    Ok(())
}

fn stage_workspace_media(fetched: Fetched) -> Result<RemoteMedia> {
    let parsed = Url::parse(&fetched.url)?;
    let mut media = RemoteMedia {
        dir: tempfile::Builder::new()
            .prefix("motioon-remote-media-")
            .tempdir()?,
        source: fetched.url,
        files: Vec::new(),
        skipped: Vec::new(),
    };
    let name = url_file_name(&parsed).unwrap_or("media");
    let zip = matches!(fetched.body.get(..4), Some(b"PK\x03\x04" | b"PK\x05\x06"));
    if name.to_ascii_lowercase().ends_with(".zip") && !zip {
        bail!("the URL did not return a ZIP archive");
    }
    if zip {
        stage_archive(&mut media, &fetched.body)?;
        return Ok(media);
    }
    let Some(found) = downloaded_type(&fetched.body, &fetched.content_type, &parsed) else {
        let stated = fetched.content_type.split(';').next().unwrap_or_default();
        bail!(
            "this URL is not a media file or a ZIP (it is {}); inspect_website lists a site's media",
            if stated.is_empty() {
                "of no stated type"
            } else {
                stated
            }
        )
    };
    // The URL's own name is kept when it names the same type (".jpeg" for a JPEG).
    let name = match archive_member(name).and_then(|n| media_type::for_path(Path::new(n))) {
        Some(named) if named.mime == found.mime => name.to_string(),
        _ => format!("{}.{}", url_stem(&parsed, "media"), found.ext),
    };
    let source = media.source.clone();
    stage_file(&mut media, &fetched.body, &name, source)?;
    Ok(media)
}

/// At most this much of one file of an archive, and of all of them together.
const MAX_ARCHIVE_ENTRY: u64 = 30 << 20;
const MAX_ARCHIVE_EXPANDED: u64 = 100 << 20;
/// At most this many entries in an archive.
const MAX_ARCHIVE_ENTRIES: usize = 1024;

/// Stages the media of a ZIP archive. The archive is listed first (an archive of too many
/// entries is refused before it is read), then its media entries are read in one run of tar
/// that writes them out as a tar stream: each entry's size comes before its bytes, so the
/// limits are checked before anything is written, and an archive that expands without bound
/// is refused rather than extracted. Nothing is extracted to disk by tar itself, so no entry
/// can be written outside the staging folder whatever its path says.
fn stage_archive(media: &mut RemoteMedia, body: &[u8]) -> Result<()> {
    use std::io::Read;
    use std::process::Stdio;
    let archive = media.dir.path().join("source.zip");
    std::fs::write(&archive, body)?;
    let mut listing = Command::new("/usr/bin/tar")
        .arg("-tf")
        .arg(&archive)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    // A listing longer than 1024 entries of 256 characters is refused unread.
    let mut names = String::new();
    let listed = listing
        .stdout
        .take()
        .context("could not list the archive")?
        .take((1 << 18) + 1)
        .read_to_string(&mut names);
    if listed.is_err() || names.len() > 1 << 18 {
        let _ = listing.kill();
        let _ = listing.wait();
        bail!("the archive could not be listed or has more than {MAX_ARCHIVE_ENTRIES} entries");
    }
    if !listing.wait()?.success() || names.lines().count() > MAX_ARCHIVE_ENTRIES {
        bail!("the archive could not be listed or has more than {MAX_ARCHIVE_ENTRIES} entries");
    }
    let mut wanted = Vec::new();
    for member in names.lines().filter(|name| !name.ends_with('/')) {
        if archive_member(member).is_some() && !wanted.contains(&member) {
            wanted.push(member);
        } else {
            media.skipped.push(format!(
                "{member}: not media, or a path outside the archive"
            ));
        }
    }
    if wanted.is_empty() {
        return Ok(());
    }
    let mut child = Command::new("/usr/bin/tar")
        .args(["-cf", "-", "--format", "pax"])
        .args(wanted.iter().map(|member| format!("--include={member}")))
        .arg(format!("@{}", archive.display()))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut stream =
        std::io::BufReader::new(child.stdout.take().context("could not read the archive")?);
    let mut staged = HashSet::new();
    let read = tar_files(
        &mut stream,
        MAX_ARCHIVE_ENTRY,
        MAX_ARCHIVE_EXPANDED,
        |member, bytes| {
            // tar's patterns may match more than the names given: each path is checked again.
            let Some(name) = archive_member(member).filter(|_| wanted.contains(&member)) else {
                return Ok(());
            };
            if !staged.insert(member.to_string()) {
                return Ok(());
            }
            let source = format!("{} (archive entry: {member})", media.source);
            if bytes.is_empty() {
                media.skipped.push(format!("{source}: empty"));
                return Ok(());
            }
            stage_file(media, &bytes, name, source)
        },
    );
    if let Err(error) = read {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    let _ = child.wait();
    for member in wanted.iter().filter(|member| !staged.contains(**member)) {
        media
            .skipped
            .push(format!("{member}: could not be read from the archive"));
    }
    Ok(())
}

/// Reads the regular files of a tar stream (ustar headers, with pax records for long paths),
/// handing each one's path and bytes to `file`. A file's size is checked against `per_file`,
/// and all of them against `total`, before its bytes are read.
fn tar_files(
    stream: &mut impl std::io::Read,
    per_file: u64,
    total: u64,
    mut file: impl FnMut(&str, Vec<u8>) -> Result<()>,
) -> Result<()> {
    fn skip(stream: &mut impl std::io::Read, n: u64) -> Result<()> {
        if std::io::copy(&mut std::io::Read::take(stream, n), &mut std::io::sink())? != n {
            bail!("the archive ended in the middle of an entry");
        }
        Ok(())
    }
    let mut used = 0;
    let mut pax_path = None;
    let mut pax_size = None;
    // An entry of the archive can come with a pax header before it, hence twice the entries.
    for _ in 0..2 * MAX_ARCHIVE_ENTRIES + 1 {
        let mut header = [0u8; 512];
        stream.read_exact(&mut header)?;
        if header.iter().all(|&b| b == 0) {
            return Ok(());
        }
        let field = |range: std::ops::Range<usize>| {
            let raw = &header[range];
            let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
            String::from_utf8_lossy(&raw[..end]).into_owned()
        };
        let mut size = u64::from_str_radix(field(124..136).trim(), 8)
            .context("the archive has an entry of unreadable size")?;
        let kind = header[156];
        if kind != b'x'
            && let Some(pax) = pax_size.take()
        {
            size = pax;
        }
        let padding = size.next_multiple_of(512) - size;
        match kind {
            b'0' | 0 => {
                let path = pax_path.take().unwrap_or_else(|| match field(345..500) {
                    prefix if prefix.is_empty() => field(0..100),
                    prefix => format!("{prefix}/{}", field(0..100)),
                });
                if size > per_file || used + size > total {
                    bail!(
                        "the archive is larger than an import allows (at most {} MB a file, {} MB in all)",
                        per_file >> 20,
                        total >> 20
                    );
                }
                used += size;
                let mut bytes = vec![0; size as usize];
                stream.read_exact(&mut bytes)?;
                skip(stream, padding)?;
                file(&path, bytes)?;
            }
            b'x' => {
                if size > 64 << 10 {
                    bail!("the archive has an entry header larger than 64 KB");
                }
                let mut records = vec![0; size as usize];
                stream.read_exact(&mut records)?;
                skip(stream, padding)?;
                for (key, value) in pax_records(&records) {
                    match key.as_str() {
                        "path" => pax_path = Some(value),
                        "size" => pax_size = value.parse().ok(),
                        _ => {}
                    }
                }
            }
            _ => {
                // Folders, links and global headers: passed over (they carry no media).
                pax_path = None;
                if size > 64 << 10 {
                    bail!("the archive has an entry header larger than 64 KB");
                }
                skip(stream, size + padding)?;
            }
        }
    }
    bail!("the archive has more than {MAX_ARCHIVE_ENTRIES} entries")
}

/// The `key=value` records of a pax header, each written as `<length> key=value\n`.
fn pax_records(mut data: &[u8]) -> Vec<(String, String)> {
    let mut records = Vec::new();
    while let Some(space) = data.iter().position(|&b| b == b' ') {
        let Some(len) = std::str::from_utf8(&data[..space])
            .ok()
            .and_then(|n| n.parse::<usize>().ok())
        else {
            break;
        };
        if len <= space + 1 || len > data.len() {
            break;
        }
        let record = String::from_utf8_lossy(&data[space + 1..len - 1]);
        if let Some((key, value)) = record.split_once('=') {
            records.push((key.to_string(), value.to_string()));
        }
        data = &data[len..];
    }
    records
}

// ---------------------------------------------------------------------------
// Inspecting a site
// ---------------------------------------------------------------------------

/// What a site says about itself and its brand.
#[derive(Debug, Default)]
pub struct SiteInfo {
    pub url: String,
    pub title: String,
    pub description: String,
    pub theme_color: Option<String>,
    pub og_image: Option<String>,
    pub icons: Vec<String>,
    /// Logo candidates: (URL, why it is a candidate).
    pub logos: Vec<(String, String)>,
    pub headings: Vec<String>,
    /// Colors by use, most used first.
    pub colors: Vec<ColorUse>,
    /// Font families by use, most used first.
    pub fonts: Vec<FontUse>,
    pub stylesheets: usize,
    pub product_images: Vec<String>,
    pub videos: Vec<String>,
    pub archives: Vec<String>,
    pub related_pages: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ColorUse {
    /// `#rrggbb`.
    pub hex: String,
    pub count: usize,
    /// Gray, black or white.
    pub neutral: bool,
    /// CSS custom properties that hold this color (`--primary`, ...).
    pub vars: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontSource {
    /// Loaded from Google Fonts: can be added to the project with `add_font`.
    Google,
    /// Served by the site itself (`@font-face`): may be a Google font too, or a licensed one.
    SelfHosted,
    /// A system / generic family.
    System,
    Unknown,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FontUse {
    pub family: String,
    pub count: usize,
    pub source: FontSource,
}

/// Downloads the page and its stylesheets (up to 8) and extracts copy, colors, fonts and logo
/// candidates.
pub fn inspect_website(url: &str) -> Result<SiteInfo> {
    let page = fetch(url, MAX_PAGE, BROWSER_UA)?;
    let base = Url::parse(&page.url)?;
    let html = String::from_utf8_lossy(&page.body).to_string();
    let mut info = parse_html(&html, &base);

    let mut css = extract_inline_css(&html);
    let mut google_families: Vec<String> = Vec::new();
    for href in stylesheet_links(&html, &base)
        .into_iter()
        .take(MAX_STYLESHEETS)
    {
        if href.contains("fonts.googleapis.com") {
            google_families.extend(google_families_in(&href));
        }
        if let Ok(sheet) = fetch(&href, MAX_CSS, BROWSER_UA) {
            css.push('\n');
            css.push_str(&String::from_utf8_lossy(&sheet.body));
            info.stylesheets += 1;
        }
    }
    info.colors = css_colors(&css);
    info.fonts = css_fonts(&css, &google_families);
    if let Some(theme) = &info.theme_color
        && let Some(hex) = parse_color(theme).map(|c| to_hex(c.0))
    {
        info.theme_color = Some(hex);
    }
    info.url = page.url;
    Ok(info)
}

/// Whether a URL's path names a video file the app reads (its extension, in any case).
fn is_video_path(path: &str) -> bool {
    media_type::for_path(Path::new(path)).is_some_and(|t| t.kind == motioon_model::AssetKind::Video)
}

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("valid regex")
}

/// Attributes of a tag (`<meta name="x" content="y">` → {name: x, content: y}).
fn attributes(tag: &str) -> HashMap<String, String> {
    let attr = re(r#"([a-zA-Z_:][-a-zA-Z0-9_:.]*)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>]+))"#);
    attr.captures_iter(tag)
        .map(|c| {
            let v = c
                .get(2)
                .or_else(|| c.get(3))
                .or_else(|| c.get(4))
                .map_or("", |m| m.as_str());
            (c[1].to_ascii_lowercase(), decode_entities(v))
        })
        .collect()
}

fn decode_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
}

fn plain_text(html: &str) -> String {
    let text = re(r"(?s)<[^>]*>").replace_all(html, " ");
    decode_entities(&text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn absolute(base: &Url, href: &str) -> Option<String> {
    let href = href.trim();
    if href.is_empty() || href.starts_with("data:") || href.starts_with("javascript:") {
        return None;
    }
    base.join(href).ok().map(|u| u.to_string())
}

fn parse_html(html: &str, base: &Url) -> SiteInfo {
    let mut info = SiteInfo::default();
    if let Some(c) = re(r"(?is)<title[^>]*>(.*?)</title>").captures(html) {
        info.title = plain_text(&c[1]);
    }
    let mut og_title = String::new();
    for tag in re(r"(?is)<meta\s[^>]*>").find_iter(html) {
        let a = attributes(tag.as_str());
        let key = a
            .get("property")
            .or_else(|| a.get("name"))
            .map(|k| k.to_ascii_lowercase())
            .unwrap_or_default();
        let Some(content) = a.get("content").filter(|c| !c.trim().is_empty()) else {
            continue;
        };
        match key.as_str() {
            "description" => info.description = content.trim().to_string(),
            "og:description" if info.description.is_empty() => {
                info.description = content.trim().to_string()
            }
            "og:title" => og_title = content.trim().to_string(),
            "theme-color" => info.theme_color = Some(content.trim().to_string()),
            "og:video" | "og:video:url" | "og:video:secure_url" => {
                if let Some(url) = absolute(base, content)
                    && Url::parse(&url).is_ok_and(|u| {
                        matches!(u.scheme(), "http" | "https") && is_video_path(u.path())
                    })
                    && !info.videos.contains(&url)
                {
                    info.videos.push(url);
                }
            }
            "og:image" | "twitter:image" if info.og_image.is_none() => {
                info.og_image = absolute(base, content)
            }
            _ => {}
        }
    }
    if info.title.is_empty() {
        info.title = og_title;
    }
    for tag in re(r"(?is)<link\s[^>]*>").find_iter(html) {
        let a = attributes(tag.as_str());
        let rel = a
            .get("rel")
            .map(|r| r.to_ascii_lowercase())
            .unwrap_or_default();
        if (rel.contains("icon") || rel.contains("mask-icon"))
            && let Some(href) = a.get("href").and_then(|h| absolute(base, h))
            && !info.icons.contains(&href)
        {
            info.icons.push(href);
        }
    }
    for tag in re(r"(?is)<img\s[^>]*>").find_iter(html) {
        let a = attributes(tag.as_str());
        let hay = ["src", "alt", "class", "id"]
            .iter()
            .filter_map(|k| a.get(*k))
            .map(|v| v.to_ascii_lowercase())
            .collect::<Vec<_>>()
            .join(" ");
        if hay.contains("logo")
            && let Some(src) = a.get("src").and_then(|s| absolute(base, s))
            && !info.logos.iter().any(|(u, _)| *u == src)
        {
            let why = match a.get("alt").filter(|s| !s.is_empty()) {
                Some(alt) => format!("<img alt=\"{alt}\">"),
                None => "<img> with \"logo\" in its name".to_string(),
            };
            info.logos.push((src, why));
        }
    }
    let add = |list: &mut Vec<String>, url: String| {
        if list.len() < 24 && !list.contains(&url) {
            list.push(url);
        }
    };
    if let Some(image) = info.og_image.clone() {
        add(&mut info.product_images, image);
    }
    for tag in re(r"(?is)<(?:img|video|source|a)\s[^>]*>").find_iter(html) {
        let raw = tag.as_str();
        let tag_name = raw[1..]
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let attrs = attributes(raw);
        let key = if tag_name == "a" { "href" } else { "src" };
        let Some(url) = attrs
            .get(key)
            .or_else(|| attrs.get("data-src"))
            .and_then(|s| absolute(base, s))
        else {
            continue;
        };
        let Ok(parsed) = Url::parse(&url) else {
            continue;
        };
        if !matches!(parsed.scheme(), "http" | "https") {
            continue;
        }
        let path = parsed.path().to_ascii_lowercase();
        if path.ends_with(".zip") {
            add(&mut info.archives, url);
        } else if is_video_path(&path) {
            add(&mut info.videos, url);
        } else if tag_name == "img" && !info.logos.iter().any(|(logo, _)| logo == &url) {
            add(&mut info.product_images, url);
        } else if tag_name == "a"
            && parsed.host_str() == base.host_str()
            && ["brand", "changelog", "product", "features", "press"]
                .iter()
                .any(|name| path.trim_matches('/').split('/').any(|part| part == *name))
        {
            add(&mut info.related_pages, url);
        }
    }
    // Some sites embed their player sources as data rather than a video tag.
    let video_exts: Vec<&str> = media_type::MEDIA_TYPES
        .iter()
        .filter(|t| t.kind == motioon_model::AssetKind::Video)
        .map(|t| t.ext)
        .collect();
    let embedded = format!(r#"https?://[^"'<>\s\\]+?\.(?:{})"#, video_exts.join("|"));
    for url in re(&embedded).find_iter(html) {
        add(&mut info.videos, decode_entities(url.as_str()));
    }
    for c in re(r"(?is)<h([1-3])[^>]*>(.*?)</h[1-3]>").captures_iter(html) {
        let t = plain_text(&c[2]);
        if !t.is_empty() && t.chars().count() <= 160 && !info.headings.contains(&t) {
            info.headings.push(format!("h{}: {t}", &c[1]));
        }
        if info.headings.len() >= 12 {
            break;
        }
    }
    info
}

fn extract_inline_css(html: &str) -> String {
    let mut css = String::new();
    for c in re(r"(?is)<style[^>]*>(.*?)</style>").captures_iter(html) {
        css.push_str(&c[1]);
        css.push('\n');
    }
    // Inline style attributes count as use too.
    for c in re(r#"(?is)\sstyle\s*=\s*"([^"]*)""#).captures_iter(html) {
        css.push_str("x{");
        css.push_str(&decode_entities(&c[1]));
        css.push_str("}\n");
    }
    css
}

fn stylesheet_links(html: &str, base: &Url) -> Vec<String> {
    let mut out = Vec::new();
    for tag in re(r"(?is)<link\s[^>]*>").find_iter(html) {
        let a = attributes(tag.as_str());
        let rel = a
            .get("rel")
            .map(|r| r.to_ascii_lowercase())
            .unwrap_or_default();
        let is_css = rel.split_whitespace().any(|r| r == "stylesheet")
            || (rel.contains("preload") && a.get("as").is_some_and(|v| v == "style"));
        if is_css
            && let Some(href) = a.get("href").and_then(|h| absolute(base, h))
            && !out.contains(&href)
        {
            out.push(href);
        }
    }
    out
}

/// Families in a Google Fonts stylesheet URL (`?family=Inter:wght@400;700&family=DM+Serif`).
fn google_families_in(href: &str) -> Vec<String> {
    let Ok(u) = Url::parse(href) else {
        return Vec::new();
    };
    u.query_pairs()
        .filter(|(k, _)| k == "family")
        .flat_map(|(_, v)| {
            // css (v1) separates families with `|`.
            v.split('|')
                .map(|f| f.split(':').next().unwrap_or_default().replace('+', " "))
                .collect::<Vec<_>>()
        })
        .filter(|f| !f.trim().is_empty())
        .collect()
}

// ---- Colors ----

/// An sRGB color (0..255) and its alpha.
#[derive(Clone, Copy)]
struct Rgba([u8; 3], f64);

/// The color as the brand kit writes it ("#1d4ed8"): the model's own spelling of a color.
fn to_hex(c: [u8; 3]) -> String {
    motioon_model::Color::from_rgb(u32::from_be_bytes([0, c[0], c[1], c[2]])).to_string()
}

fn clamp_byte(v: f64) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Numbers in a color function: `rgb(1 2 3 / 50%)`, `rgba(1, 2, 3, .5)`, `oklch(0.6 0.2 250)`.
fn numbers(args: &str) -> Vec<(f64, bool)> {
    re(r"-?[\d.]+(?:e-?\d+)?%?")
        .find_iter(args)
        .filter_map(|m| {
            let s = m.as_str();
            let pct = s.ends_with('%');
            s.trim_end_matches('%')
                .parse::<f64>()
                .ok()
                .map(|v| (v, pct))
        })
        .collect()
}

fn hsl_to_rgb(h: f64, s: f64, l: f64) -> [u8; 3] {
    let h = h.rem_euclid(360.0) / 360.0;
    if s <= 0.0 {
        let v = clamp_byte(l);
        return [v, v, v];
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let f = |mut t: f64| {
        t = t.rem_euclid(1.0);
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [
        clamp_byte(f(h + 1.0 / 3.0)),
        clamp_byte(f(h)),
        clamp_byte(f(h - 1.0 / 3.0)),
    ]
}

fn oklab_to_rgb(l: f64, a: f64, b: f64) -> [u8; 3] {
    let l_ = l + 0.396_337_777_4 * a + 0.215_803_757_3 * b;
    let m_ = l - 0.105_561_345_8 * a - 0.063_854_172_8 * b;
    let s_ = l - 0.089_484_177_5 * a - 1.291_485_548 * b;
    let (l3, m3, s3) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
    let lin = [
        4.076_741_662_1 * l3 - 3.307_711_591_3 * m3 + 0.230_969_929_2 * s3,
        -1.268_438_004_6 * l3 + 2.609_757_401_1 * m3 - 0.341_319_396_5 * s3,
        -0.004_196_086_3 * l3 - 0.703_418_614_7 * m3 + 1.707_614_701 * s3,
    ];
    lin.map(|c| {
        let c = c.clamp(0.0, 1.0);
        let v = if c <= 0.003_130_8 {
            12.92 * c
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        };
        clamp_byte(v)
    })
}

/// A CSS color value (hex, rgb, hsl, oklch, oklab, or bare `H S% L%` components as used by
/// shadcn-style variables). Keywords other than `white` / `black` are ignored.
fn parse_color(v: &str) -> Option<Rgba> {
    let v = v.trim().to_ascii_lowercase();
    if v.starts_with('#') {
        // The model reads hex as the brand kit does (#rgb, #rgba, #rrggbb, #rrggbbaa).
        let c: motioon_model::Color = v.parse().ok()?;
        let byte = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
        return Some(Rgba([byte(c.r), byte(c.g), byte(c.b)], c.a as f64));
    }
    match v.as_str() {
        "white" => return Some(Rgba([255, 255, 255], 1.0)),
        "black" => return Some(Rgba([0, 0, 0], 1.0)),
        _ => {}
    }
    let (name, args) = v.split_once('(').unwrap_or(("", v.as_str()));
    let n = numbers(args.trim_end_matches(')'));
    let alpha = |i: usize| {
        n.get(i)
            .map_or(1.0, |(a, pct)| if *pct { a / 100.0 } else { *a })
    };
    let channel = |(v, pct): (f64, bool)| if pct { v / 100.0 } else { v / 255.0 };
    match name.trim() {
        "rgb" | "rgba" if n.len() >= 3 => Some(Rgba(
            [channel(n[0]), channel(n[1]), channel(n[2])].map(clamp_byte),
            alpha(3),
        )),
        "hsl" | "hsla" if n.len() >= 3 => Some(Rgba(
            hsl_to_rgb(n[0].0, n[1].0 / 100.0, n[2].0 / 100.0),
            alpha(3),
        )),
        "oklch" if n.len() >= 3 => {
            let l = if n[0].1 { n[0].0 / 100.0 } else { n[0].0 };
            let c = if n[1].1 { n[1].0 / 100.0 * 0.4 } else { n[1].0 };
            let h = n[2].0.to_radians();
            Some(Rgba(oklab_to_rgb(l, c * h.cos(), c * h.sin()), alpha(3)))
        }
        "oklab" if n.len() >= 3 => {
            let l = if n[0].1 { n[0].0 / 100.0 } else { n[0].0 };
            Some(Rgba(oklab_to_rgb(l, n[1].0, n[2].0), alpha(3)))
        }
        // Bare HSL components: `222.2 47.4% 11.2%`.
        "" if n.len() == 3 && !n[0].1 && n[1].1 && n[2].1 => Some(Rgba(
            hsl_to_rgb(n[0].0, n[1].0 / 100.0, n[2].0 / 100.0),
            1.0,
        )),
        _ => None,
    }
}

fn is_neutral(c: [u8; 3]) -> bool {
    let (mx, mn) = (
        *c.iter().max().unwrap() as f64,
        *c.iter().min().unwrap() as f64,
    );
    let l = (mx + mn) / 510.0;
    let s = if mx == mn {
        0.0
    } else {
        (mx - mn) / 255.0 / (1.0 - (2.0 * l - 1.0).abs()).max(1e-6)
    };
    s < 0.12 || l < 0.06 || l > 0.96
}

fn strip_comments(css: &str) -> String {
    re(r"(?s)/\*.*?\*/").replace_all(css, "").to_string()
}

/// Colors in the CSS ranked by use. Values of custom properties count once per `var(--x)` use.
fn css_colors(css: &str) -> Vec<ColorUse> {
    let css = strip_comments(css);
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut vars_of: HashMap<String, Vec<String>> = HashMap::new();
    // Custom properties holding a color.
    let decl = re(r"(--[a-zA-Z0-9_-]+)\s*:\s*([^;{}]+)");
    let mut var_color: HashMap<String, String> = HashMap::new();
    for c in decl.captures_iter(&css) {
        if let Some(col) = parse_color(&c[2]).filter(|c| c.1 >= 0.5) {
            let hex = to_hex(col.0);
            var_color.insert(c[1].to_string(), hex.clone());
            let names = vars_of.entry(hex).or_default();
            if !names.contains(&c[1].to_string()) && names.len() < 4 {
                names.push(c[1].to_string());
            }
        }
    }
    // Uses through variables.
    for c in re(r"var\(\s*(--[a-zA-Z0-9_-]+)").captures_iter(&css) {
        if let Some(hex) = var_color.get(&c[1]) {
            *counts.entry(hex.clone()).or_default() += 1;
        }
    }
    // Literal colors.
    let literal = re(r"(?i)#[0-9a-f]{3,8}\b|\b(?:rgba?|hsla?|oklch|oklab)\([^)]*\)");
    for m in literal.find_iter(&css) {
        if let Some(col) = parse_color(m.as_str()).filter(|c| c.1 >= 0.5) {
            *counts.entry(to_hex(col.0)).or_default() += 1;
        }
    }
    for hex in vars_of.keys() {
        counts.entry(hex.clone()).or_insert(1);
    }
    let mut out: Vec<ColorUse> = counts
        .into_iter()
        .map(|(hex, count)| {
            let rgb = parse_color(&hex).map_or([0, 0, 0], |c| c.0);
            ColorUse {
                neutral: is_neutral(rgb),
                vars: vars_of.remove(&hex).unwrap_or_default(),
                hex,
                count,
            }
        })
        .collect();
    out.sort_by(|a, b| b.count.cmp(&a.count).then(a.hex.cmp(&b.hex)));
    out
}

const GENERIC_FONTS: &[&str] = &[
    "sans-serif",
    "serif",
    "monospace",
    "cursive",
    "fantasy",
    "system-ui",
    "ui-sans-serif",
    "ui-serif",
    "ui-monospace",
    "ui-rounded",
    "-apple-system",
    "blinkmacsystemfont",
    "segoe ui",
    "roboto",
    "helvetica neue",
    "helvetica",
    "arial",
    "noto sans",
    "apple color emoji",
    "segoe ui emoji",
    "segoe ui symbol",
    "noto color emoji",
    "inherit",
    "initial",
    "unset",
    "sfmono-regular",
    "menlo",
    "monaco",
    "consolas",
    "liberation mono",
    "courier new",
];

/// A family name as written in CSS, cleaned up: quotes removed, next/font's hashed names
/// (`__Inter_a1b2c3`) turned back into the family.
fn clean_family(raw: &str) -> Option<String> {
    let f = raw.trim().trim_matches(['"', '\'']).trim();
    if f.is_empty() || f.starts_with("var(") {
        return None;
    }
    let hashed = re(r"^__(.+?)_[0-9a-fA-F]{5,8}$");
    let f = match hashed.captures(f) {
        Some(c) => c[1].replace('_', " "),
        None => f.to_string(),
    };
    if f.to_ascii_lowercase().contains("fallback") {
        return None;
    }
    Some(f)
}

/// Font families in the CSS ranked by use (the first family of each `font-family` list).
fn css_fonts(css: &str, google: &[String]) -> Vec<FontUse> {
    let css = strip_comments(css);
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut self_hosted: HashSet<String> = HashSet::new();
    // Families declared with @font-face.
    for block in re(r"(?is)@font-face\s*\{([^}]*)\}").captures_iter(&css) {
        if let Some(c) = re(r"(?i)font-family\s*:\s*([^;]+)").captures(&block[1])
            && let Some(f) = clean_family(&c[1])
        {
            self_hosted.insert(f.to_ascii_lowercase());
        }
    }
    let without_faces = re(r"(?is)@font-face\s*\{[^}]*\}").replace_all(&css, "");
    // Variables holding a family list (`--font-sans: "Inter", sans-serif`).
    let mut var_family: HashMap<String, String> = HashMap::new();
    for c in
        re(r"(--[a-zA-Z0-9_-]*font[a-zA-Z0-9_-]*)\s*:\s*([^;{}]+)").captures_iter(&without_faces)
    {
        if let Some(f) = c[2].split(',').find_map(clean_family) {
            var_family.insert(c[1].to_string(), f);
        }
    }
    for c in re(r"(?i)font-family\s*:\s*([^;{}]+)").captures_iter(&without_faces) {
        let list = c[1].trim();
        let first = match re(r"^var\(\s*(--[a-zA-Z0-9_-]+)").captures(list) {
            Some(v) => var_family.get(&v[1]).cloned(),
            None => list.split(',').find_map(clean_family),
        };
        if let Some(f) = first {
            *counts.entry(f).or_default() += 1;
        }
    }
    // Shorthand `font: 600 16px/1.5 "Inter", sans-serif`.
    for c in re(r#"(?i)[;{\s]font\s*:\s*[^;{}]*?(?:\d(?:px|rem|em|%)|\d)\s*(?:/\s*[\d.]+\w*\s*)?(["']?[A-Za-z][^;{},]*)"#)
        .captures_iter(&without_faces)
    {
        if let Some(f) = clean_family(&c[1]) {
            *counts.entry(f).or_default() += 1;
        }
    }
    for g in google {
        counts.entry(g.clone()).or_insert(1);
    }
    for f in &self_hosted {
        if !counts.keys().any(|k| k.to_ascii_lowercase() == *f) {
            counts.insert(f.clone(), 1);
        }
    }
    let mut out: Vec<FontUse> = counts
        .into_iter()
        .map(|(family, count)| {
            let lower = family.to_ascii_lowercase();
            let source = if google.iter().any(|g| g.eq_ignore_ascii_case(&family)) {
                FontSource::Google
            } else if self_hosted.contains(&lower) {
                FontSource::SelfHosted
            } else if GENERIC_FONTS.contains(&lower.as_str()) {
                FontSource::System
            } else {
                FontSource::Unknown
            };
            FontUse {
                family,
                count,
                source,
            }
        })
        .collect();
    out.sort_by(|a, b| {
        (a.source == FontSource::System)
            .cmp(&(b.source == FontSource::System))
            .then(b.count.cmp(&a.count))
            .then(a.family.cmp(&b.family))
    });
    out
}

// ---------------------------------------------------------------------------
// Importing an image from a URL
// ---------------------------------------------------------------------------

/// A file name or id part from a downloaded name: at most 40 characters ("web" for none).
fn slug(s: &str) -> String {
    motioon_model::naming::slug(s, motioon_model::naming::SlugStyle::Id, "web")
        .chars()
        .take(40)
        .collect()
}

/// Downloads an image (PNG, JPEG, WebP, GIF, HEIC, AVIF, TIFF, SVG) and copies it into the
/// bundle. Returns the asset record to add. An SVG stays one: it is drawn at the size it is
/// shown, sharp at any.
pub fn import_url(bundle: &Path, url: &str, taken: &[AssetId]) -> Result<Asset> {
    let f = fetch(url, MAX_IMAGE, BROWSER_UA)?;
    let parsed = Url::parse(&f.url)?;
    let ext = match downloaded_type(&f.body, &f.content_type, &parsed) {
        Some(t) if t.kind == AssetKind::Image => t.ext,
        _ => bail!(
            "{} is not an image (content type: {})",
            f.url,
            if f.content_type.is_empty() {
                "unknown"
            } else {
                &f.content_type
            }
        ),
    };
    if ext == "svg" {
        // Read now, so a broken one is refused here rather than missing on the canvas.
        resvg::usvg::Tree::from_data(&f.body, &resvg::usvg::Options::default())
            .with_context(|| format!("{} is not an SVG this app reads", f.url))?;
    }
    // The file's name becomes the asset's: a folder of its own keeps it as it is.
    let dir = tempfile::Builder::new()
        .prefix("motioon-import-")
        .tempdir()?;
    let tmp = dir
        .path()
        .join(format!("{}.{ext}", url_stem(&parsed, "web-image")));
    std::fs::write(&tmp, &f.body)?;
    crate::import_file(bundle, &tmp, taken)
}

// ---------------------------------------------------------------------------
// Google Fonts
// ---------------------------------------------------------------------------

/// A family downloaded from Google Fonts: its font files as assets (new ones only; files the
/// project already has are reused).
pub struct AddedFont {
    pub family: String,
    pub assets: Vec<Asset>,
    /// (weight, italic) styles available after adding.
    pub styles: Vec<(u16, bool)>,
}

fn font_faces(css: &str) -> Vec<(String, u16, bool, String)> {
    let mut out = Vec::new();
    for block in re(r"(?is)@font-face\s*\{([^}]*)\}").captures_iter(css) {
        let b = &block[1];
        let family = re(r"(?i)font-family\s*:\s*([^;]+)")
            .captures(b)
            .and_then(|c| clean_family(&c[1]));
        let weight: u16 = re(r"(?i)font-weight\s*:\s*(\d+)")
            .captures(b)
            .and_then(|c| c[1].parse().ok())
            .unwrap_or(400);
        let italic = re(r"(?i)font-style\s*:\s*italic").is_match(b);
        let src = re(r"(?i)url\(\s*['\x22]?([^'\x22)]+)")
            .captures(b)
            .map(|c| c[1].to_string());
        if let (Some(family), Some(src)) = (family, src) {
            out.push((family, weight, italic, src));
        }
    }
    out
}

/// The family name a TrueType / OpenType file gives itself (name table, id 16 or 1), if it
/// has one. A file without it cannot be used: the system's text layout refuses such a font
/// outright (Google serves a few like that, e.g. "Helvetica Neue", licensed for its own
/// sites only).
pub fn font_family_name(font: &[u8]) -> Option<String> {
    let u16_at = |at: usize| {
        font.get(at..at + 2)
            .map(|b| u16::from_be_bytes([b[0], b[1]]) as usize)
    };
    let u32_at = |at: usize| {
        font.get(at..at + 4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };
    // A collection: the first font in it.
    let start = if font.starts_with(b"ttcf") {
        u32_at(12)?
    } else {
        0
    };
    let tables = u16_at(start + 4)?;
    let name = (0..tables).find_map(|i| {
        let record = start + 12 + i * 16;
        (font.get(record..record + 4)? == b"name").then(|| u32_at(record + 8))?
    })?;
    let (count, strings) = (u16_at(name + 2)?, name + u16_at(name + 4)?);
    let mut found: Option<(usize, String)> = None;
    for i in 0..count {
        let record = name + 6 + i * 12;
        let (platform, id) = (u16_at(record)?, u16_at(record + 6)?);
        if id != 1 && id != 16 {
            continue;
        }
        let at = strings + u16_at(record + 10)?;
        let raw = font.get(at..at + u16_at(record + 8)?)?;
        let text = match platform {
            // Unicode and Windows: UTF-16.
            0 | 3 => String::from_utf16_lossy(
                &raw.as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_be_bytes(*c))
                    .collect::<Vec<_>>(),
            ),
            _ => raw.iter().map(|b| *b as char).collect(),
        };
        let text = text.trim().to_string();
        // The typographic family (16) is preferred over the legacy one (1).
        if !text.is_empty() && found.as_ref().is_none_or(|(best, _)| id > *best) {
            found = Some((id, text));
        }
    }
    found.map(|(_, text)| text)
}

/// Downloads `family` from Google Fonts (TrueType) in the given weights (and italics) into
/// `assets/fonts/`.
pub fn add_google_font(
    bundle: &Path,
    family: &str,
    weights: &[u16],
    italic: bool,
    existing: &[Asset],
) -> Result<AddedFont> {
    let family = family.trim();
    if family.is_empty() {
        bail!("family is empty");
    }
    // No weights asked for: the whole family.
    let all = weights.is_empty();
    let mut weights: Vec<u16> = weights
        .iter()
        .map(|w| (*w).clamp(100, 900) / 100 * 100)
        .collect();
    weights.sort_unstable();
    weights.dedup();
    let spec_of = |weights: &[u16]| {
        if italic {
            let list = weights
                .iter()
                .flat_map(|w| [format!("0,{w}"), format!("1,{w}")])
                .collect::<Vec<_>>()
                .join(";");
            format!("ital,wght@{list}")
        } else {
            let list = weights.iter().map(|w| w.to_string()).collect::<Vec<_>>();
            format!("wght@{}", list.join(";"))
        }
    };
    // Names are case-sensitive on Google Fonts: as given, then in title case ("figtree" →
    // "Figtree").
    let title_case = family
        .split_whitespace()
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ");
    let mut names = vec![family.to_string()];
    if title_case != family {
        names.push(title_case);
    }
    // A request that failed for another reason than Google Fonts refusing it (offline, a
    // timeout): the family may well be there.
    let unreached: std::cell::RefCell<Option<anyhow::Error>> = Default::default();
    // The style sheet for a set of styles (`None`: the family's default style). A weight
    // the family lacks fails the whole request.
    let sheet = |spec: Option<&str>| -> Option<String> {
        names.iter().find_map(|name| {
            let query = name.replace(' ', "+");
            let url = match spec {
                Some(spec) => {
                    format!("https://fonts.googleapis.com/css2?family={query}:{spec}&display=swap")
                }
                None => format!("https://fonts.googleapis.com/css2?family={query}&display=swap"),
            };
            match fetch(&url, MAX_CSS, FONT_UA) {
                Ok(f) => Some(String::from_utf8_lossy(&f.body).to_string()),
                Err(e) => {
                    if !refused(&e) {
                        *unreached.borrow_mut() = Some(e);
                    }
                    None
                }
            }
        })
    };
    let css = if all {
        // A variable family answers for its whole range at once; otherwise every weight is
        // asked for on its own, and the ones the family has are kept (with the italic if
        // there is one, upright alone if not).
        let range = if italic { "ital,wght@0,100..900;1,100..900" } else { "wght@100..900" };
        sheet(Some(range))
            .or_else(|| {
                let found: Vec<String> = (1..=9u16)
                    .filter_map(|w| {
                        let w = w * 100;
                        sheet(Some(&spec_of(&[w]))).or_else(|| {
                            italic.then(|| sheet(Some(&format!("wght@{w}")))).flatten()
                        })
                    })
                    .collect();
                (!found.is_empty()).then(|| found.join("\n"))
            })
            .or_else(|| sheet(None))
    } else {
        sheet(Some(&spec_of(&weights))).or_else(|| sheet(None))
    }
    .ok_or_else(|| match unreached.take() {
        Some(e) => anyhow!(
            "could not reach Google Fonts for \"{family}\": {e:#} (nothing was added; try again when online)"
        ),
        None => anyhow!(
            "\"{family}\" is not on Google Fonts (check the exact family name, or pick a similar Google font)"
        ),
    })?;
    let faces = font_faces(&css);
    if faces.is_empty() {
        bail!("Google Fonts returned no font files for \"{family}\"");
    }
    let real_family = faces[0].0.clone();
    let dir = bundle.join(motioon_model::bundle::FONTS_DIR);
    std::fs::create_dir_all(&dir)?;
    let mut taken: Vec<AssetId> = existing.iter().map(|a| a.id.clone()).collect();
    let mut assets = Vec::new();
    let mut styles = Vec::new();
    let mut seen_files: HashSet<String> = HashSet::new();
    for (_, weight, italic, src) in &faces {
        styles.push((*weight, *italic));
        // Variable fonts list the same file for every weight: download it once.
        if !seen_files.insert(src.clone()) {
            continue;
        }
        let file = format!(
            "{}-{weight}{}.ttf",
            slug(&real_family),
            if *italic { "-italic" } else { "" }
        );
        let rel = PathBuf::from(motioon_model::bundle::FONTS_DIR).join(&file);
        let rel_str = rel.to_string_lossy().to_string();
        if existing.iter().any(|a| a.path == rel_str) {
            continue;
        }
        let f = fetch(src, MAX_FONT, FONT_UA)?;
        let is_font = f.body.starts_with(&[0, 1, 0, 0])
            || f.body.starts_with(b"OTTO")
            || f.body.starts_with(b"true");
        if !is_font {
            bail!("{src} is not a TrueType / OpenType font");
        }
        if font_family_name(&f.body).is_none() {
            bail!(
                "Google Fonts has \"{real_family}\" only as a font for its own sites (the file \
                 has no family name and cannot be used). Pick another family; if it is installed \
                 on this Mac it already works without downloading."
            );
        }
        std::fs::write(bundle.join(&rel), &f.body)?;
        let base = format!(
            "font-{}-{weight}{}",
            slug(&real_family),
            if *italic { "-italic" } else { "" }
        );
        let id = motioon_model::naming::unique_id(&base, |id| taken.iter().any(|t| t.0 == id));
        taken.push(AssetId(id.clone()));
        assets.push(Asset {
            id: AssetId(id),
            name: real_family.clone(),
            path: rel_str,
            kind: AssetKind::Font,
            width: 0,
            height: 0,
            duration: None,
            fps: None,
            has_audio: false,
        });
    }
    styles.sort_unstable();
    styles.dedup();
    Ok(AddedFont {
        family: real_family,
        assets,
        styles,
    })
}

/// Downloads a direct image or video response to disk without holding it in memory (at most
/// 512 MB, in at most 60 s; `cancelled` stops it) and imports it into the bundle.
pub fn import_reference_url(
    bundle: &Path,
    raw: &str,
    taken: &[AssetId],
    cancelled: impl Fn() -> bool,
) -> Result<Asset> {
    let dir = tempfile::Builder::new()
        .prefix("motioon-reference-")
        .tempdir()?;
    let download_file = dir.path().join("download");
    let (url, content_type) = download(
        raw,
        &download_file,
        &Limits {
            max: 512 << 20,
            seconds: 60.0,
            user_agent: BROWSER_UA,
            cancelled: Some(&cancelled),
        },
    )?;
    let head = {
        use std::io::Read;
        let mut head = Vec::with_capacity(512);
        std::fs::File::open(&download_file)?
            .take(512)
            .read_to_end(&mut head)?;
        head
    };
    let ext = match downloaded_type(&head, &content_type, &url) {
        Some(t) if matches!(t.kind, AssetKind::Image | AssetKind::Video) => t.ext,
        _ => bail!("expected an image or video response, got '{content_type}'"),
    };
    let named = dir
        .path()
        .join(format!("{}.{ext}", url_stem(&url, "reference")));
    std::fs::rename(&download_file, &named)?;
    crate::check_reference(&named)?;
    if cancelled() {
        bail!("reference download canceled");
    }
    crate::import_file(bundle, &named, taken)
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_a_refusal_of_the_server_counts_as_not_there() {
        let status = |code| {
            anyhow::Error::from(super::HttpStatus {
                url: url::Url::parse("https://fonts.googleapis.com/css2").unwrap(),
                code,
            })
        };
        assert!(super::refused(&status(400)));
        assert!(super::refused(&status(404)));
        // The service failing, or not reached at all, says nothing about the family.
        assert!(!super::refused(&status(503)));
        assert!(!super::refused(&anyhow::anyhow!(
            "could not download https://fonts.googleapis.com/: Could not resolve host"
        )));
        assert_eq!(
            status(400).to_string(),
            "https://fonts.googleapis.com/css2 answered HTTP 400"
        );
    }

    #[test]
    fn a_font_file_says_its_family_or_is_refused() {
        let figtree = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures/full.motioon/assets/fonts/figtree-400.ttf"),
        )
        .unwrap();
        assert_eq!(
            super::font_family_name(&figtree).as_deref(),
            Some("Figtree")
        );

        // One table, `name`, with a single record: the family (id 1), Windows, UTF-16.
        let font = |family: &str| {
            let text: Vec<u8> = family.encode_utf16().flat_map(u16::to_be_bytes).collect();
            let mut f = vec![0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
            f.extend(b"name");
            f.extend([0, 0, 0, 0, 0, 0, 0, 28]);
            f.extend((18 + text.len() as u32).to_be_bytes());
            f.extend([0, 0, 0, 1, 0, 18]);
            f.extend([0, 3, 0, 1, 4, 9, 0, 1]);
            f.extend((text.len() as u16).to_be_bytes());
            f.extend([0, 0]);
            f.extend(text);
            f
        };
        assert_eq!(
            super::font_family_name(&font("Inter")).as_deref(),
            Some("Inter")
        );
        // What Google serves for "Helvetica Neue": the record is there, the name is empty.
        assert_eq!(super::font_family_name(&font("")), None);
        assert_eq!(super::font_family_name(b"not a font"), None);
    }

    use super::*;

    #[test]
    fn refuses_local_urls() {
        for u in [
            "file:///etc/passwd",
            "http://localhost:3000",
            "http://127.0.0.1/",
            "http://192.168.1.4/x",
            "http://10.0.0.1",
            "http://[::1]/",
            "http://printer.local/",
            "ftp://example.com",
        ] {
            assert!(check_url(u).is_err(), "{u}");
        }
        assert!(check_url("https://example.com/a?b=1").is_ok());
    }

    #[test]
    fn css_colors_are_read_in_every_notation() {
        let hex = |s: &str| parse_color(s).map(|c| to_hex(c.0));
        assert_eq!(hex("#7C5CFF").as_deref(), Some("#7c5cff"));
        assert_eq!(hex("#fff").as_deref(), Some("#ffffff"));
        assert_eq!(hex("rgb(124, 92, 255)").as_deref(), Some("#7c5cff"));
        assert_eq!(hex("rgb(124 92 255 / 50%)").as_deref(), Some("#7c5cff"));
        assert_eq!(hex("hsl(0, 100%, 50%)").as_deref(), Some("#ff0000"));
        assert_eq!(hex("0 100% 50%").as_deref(), Some("#ff0000"));
        // oklch(62.8% 0.2577 29.23) is sRGB red.
        assert_eq!(hex("oklch(62.8% 0.2577 29.23)").as_deref(), Some("#ff0000"));
        assert!(hex("red").is_none());
        assert!(parse_color("rgba(0,0,0,0.1)").is_some_and(|c| c.1 < 0.5));
    }

    #[test]
    fn ranks_brand_colors_and_fonts() {
        let css = r#"
            :root { --primary: #7c5cff; --background: #ffffff; --font-sans: "__Inter_a1b2c3", "__Inter_Fallback_a1b2c3"; }
            @font-face { font-family: '__Inter_a1b2c3'; src: url(/_next/static/media/x.woff2); }
            /* #123456 is a comment */
            .btn { background: var(--primary); color: #fff; font-family: var(--font-sans); }
            .cta { background: var(--primary); }
            .link { color: rgb(124, 92, 255); }
            h1 { font-family: "Cal Sans", sans-serif; }
            body { font-family: var(--font-sans); background: var(--background); }
        "#;
        let colors = css_colors(css);
        assert_eq!(colors[0].hex, "#7c5cff");
        // Its definition, two `var(--primary)` uses and the rgb() literal.
        assert_eq!(colors[0].count, 4);
        assert_eq!(colors[0].vars, ["--primary"]);
        assert!(!colors[0].neutral);
        assert!(colors.iter().all(|c| c.hex != "#123456"));
        assert!(colors.iter().find(|c| c.hex == "#ffffff").unwrap().neutral);

        let fonts = css_fonts(css, &["Space Grotesk".to_string()]);
        let inter = fonts.iter().find(|f| f.family == "Inter").unwrap();
        assert_eq!((inter.count, inter.source), (2, FontSource::SelfHosted));
        assert_eq!(fonts[0].family, "Inter");
        assert!(
            fonts
                .iter()
                .any(|f| f.family == "Cal Sans" && f.source == FontSource::Unknown)
        );
        assert!(
            fonts
                .iter()
                .any(|f| f.family == "Space Grotesk" && f.source == FontSource::Google)
        );
    }

    #[test]
    fn reads_page_metadata() {
        let base = Url::parse("https://example.com/en/").unwrap();
        let html = r##"<html><head><title>Acme &amp; Co</title>
            <meta name="description" content="Ship faster.">
            <meta property="og:image" content="/og.png">
            <meta name="theme-color" content="#0f172a">
            <link rel="icon" href="/favicon.svg">
            <link rel="stylesheet" href="styles/main.css">
            <link href="https://fonts.googleapis.com/css2?family=DM+Sans:wght@400;700&family=Inter" rel="stylesheet">
            </head><body><img class="site-logo" src="logo.svg" alt="Acme"><h1>Build <em>it</em></h1></body></html>"##;
        let info = parse_html(html, &base);
        assert_eq!(info.title, "Acme & Co");
        assert_eq!(info.description, "Ship faster.");
        assert_eq!(info.og_image.as_deref(), Some("https://example.com/og.png"));
        assert_eq!(info.theme_color.as_deref(), Some("#0f172a"));
        assert_eq!(info.icons, ["https://example.com/favicon.svg"]);
        assert_eq!(info.logos[0].0, "https://example.com/en/logo.svg");
        assert_eq!(info.headings, ["h1: Build it"]);
        let sheets = stylesheet_links(html, &base);
        assert_eq!(sheets[0], "https://example.com/en/styles/main.css");
        assert_eq!(google_families_in(&sheets[1]), ["DM Sans", "Inter"]);
    }

    #[test]
    fn a_google_font_face_gives_its_family_weight_style_and_file() {
        let css = "@font-face {\n font-family: 'Inter';\n font-style: normal;\n font-weight: 700;\n src: url(https://fonts.gstatic.com/s/inter/v20/x.ttf) format('truetype');\n}";
        assert_eq!(
            font_faces(css),
            [(
                "Inter".to_string(),
                700,
                false,
                "https://fonts.gstatic.com/s/inter/v20/x.ttf".to_string()
            )]
        );
    }

    #[test]
    fn an_svg_is_a_picture_drawn_at_the_size_it_is_asked_for() {
        let dir = std::env::temp_dir().join(format!("motioon-svg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("logo.svg");
        std::fs::write(&path, br##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="#7c5cff"/></svg>"##).unwrap();
        // As a picture it is a logo's size, not its own 40 × 20.
        let info = crate::probe(&path).unwrap();
        assert_eq!(
            (info.kind, info.width, info.height),
            (crate::MediaKind::Image, 1024, 512)
        );
        // Drawn at what the engine asks, larger than that too: it stays sharp.
        let p = crate::decode_image(&path, Some((3000, 3000))).unwrap();
        assert_eq!((p.width, p.height), (3000, 1500));
        let p = crate::decode_image(&path, Some((64, 64))).unwrap();
        assert_eq!((p.width, p.height), (64, 32));
        // Its color, premultiplied as every picture is (opaque here).
        assert_eq!(&p.rgba[..4], &[0x7c, 0x5c, 0xff, 0xff]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_brand_page_distinguishes_media_from_archive_candidates() {
        let site = parse_html(
            r#"
            <img src="/logo.svg" alt="Brand logo">
            <img src="/product/screenshot.png" alt="Product screenshot">
            <video><source src="/demo.mp4" type="video/mp4"></video>
            <a href="/brand/download.zip">Brand assets</a>
            <a href="/changelog/latest">New release</a>
        "#,
            &Url::parse("https://example.com/brand").unwrap(),
        );
        assert_eq!(site.logos[0].0, "https://example.com/logo.svg");
        assert_eq!(
            site.product_images,
            ["https://example.com/product/screenshot.png"]
        );
        assert_eq!(site.videos, ["https://example.com/demo.mp4"]);
        assert_eq!(site.archives, ["https://example.com/brand/download.zip"]);
        assert_eq!(site.related_pages, ["https://example.com/changelog/latest"]);
    }

    /// A ZIP of `files` (name, bytes), downloaded from https://example.com/brand.zip.
    fn zipped(files: &[(&str, &[u8])]) -> (tempfile::TempDir, Fetched) {
        let folder = tempfile::tempdir().unwrap();
        for (name, bytes) in files {
            let path = folder.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        }
        let archive = folder.path().join("brand.zip");
        assert!(
            Command::new("/usr/bin/zip")
                .current_dir(folder.path())
                .arg("-q")
                .arg(&archive)
                .args(files.iter().map(|(name, _)| name))
                .status()
                .unwrap()
                .success()
        );
        let fetched = Fetched {
            url: "https://example.com/brand.zip".into(),
            content_type: "application/zip".into(),
            body: std::fs::read(archive).unwrap(),
        };
        (folder, fetched)
    }

    const SQUARE: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><rect width="32" height="32"/></svg>"#;

    #[test]
    fn an_archive_stages_supported_media_and_reports_skipped_files() {
        let (_folder, fetched) = zipped(&[
            ("logo.svg", SQUARE),
            ("readme.txt", b"Brand archive"),
            ("dark/logo-white.svg", SQUARE),
        ]);
        let staged = stage_workspace_media(fetched).unwrap();
        assert_eq!(staged.files.len(), 2, "{:?}", staged.skipped);
        assert!(staged.files[0].1.ends_with("(archive entry: logo.svg)"));
        assert!(
            staged.files[1]
                .1
                .ends_with("(archive entry: dark/logo-white.svg)")
        );
        assert!(
            staged
                .files
                .iter()
                .all(|(path, _, _)| path.starts_with(staged.dir.path()))
        );
        assert!(staged.skipped[0].contains("readme.txt"));
        assert!(archive_member("../../logo.svg").is_none());
        assert!(archive_member("/logo.svg").is_none());
    }

    #[test]
    fn an_archive_that_expands_past_the_limit_is_refused() {
        // Zeros compress to almost nothing: a small download that would be a large file.
        let big = vec![0u8; (MAX_ARCHIVE_ENTRY + 1) as usize];
        let (_folder, fetched) = zipped(&[("huge.png", &big)]);
        assert!(fetched.body.len() < 1 << 20);
        let error = stage_workspace_media(fetched).err().unwrap().to_string();
        assert!(error.contains("larger than an import allows"), "{error}");
    }

    #[test]
    fn a_long_path_in_an_archive_is_read_from_its_pax_record() {
        let deep = format!("{}/logo.svg", ["folder"; 20].join("/"));
        let (_folder, fetched) = zipped(&[(&deep, SQUARE)]);
        let staged = stage_workspace_media(fetched).unwrap();
        assert_eq!(staged.files.len(), 1, "{:?}", staged.skipped);
        assert!(
            staged.files[0]
                .1
                .ends_with(&format!("(archive entry: {deep})"))
        );
    }

    #[test]
    fn a_download_is_named_for_what_its_bytes_are() {
        let mut png = Vec::new();
        image::RgbaImage::new(4, 4)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let staged_name = |url: &str, content_type: &str| {
            let staged = stage_workspace_media(Fetched {
                url: url.into(),
                content_type: content_type.into(),
                body: png.clone(),
            })
            .unwrap();
            assert_eq!(staged.files.len(), 1, "{:?}", staged.skipped);
            let name = staged.files[0].0.file_name().unwrap();
            name.to_string_lossy().into_owned()
        };
        // No extension and no useful type: the bytes say PNG.
        assert_eq!(
            staged_name("https://example.com/shots/hero", "application/octet-stream"),
            "hero.png"
        );
        // A name that says something else is not kept.
        assert_eq!(
            staged_name("https://example.com/hero.jpg", "image/jpeg"),
            "hero.png"
        );
        assert_eq!(
            staged_name("https://example.com/Hero%20Shot.png", "image/png"),
            "Hero%20Shot.png"
        );
    }

    #[test]
    fn remote_import_refuses_local_and_non_public_addresses() {
        assert!(download_workspace_media("http://127.0.0.1/logo.svg").is_err());
        assert!(!public_address("::ffff:10.1.2.3".parse().unwrap()));
        assert!(!public_address("100.64.0.1".parse().unwrap()));
        assert!(!public_address("fd00::1".parse().unwrap()));
        assert!(public_address("1.1.1.1".parse().unwrap()));
    }
}
