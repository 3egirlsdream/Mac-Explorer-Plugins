use macexplorer_plugin_sdk::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SvnRepoInfo {
    pub url: String,
    pub relative_url: String,
    pub revision: String,
    pub root_url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SvnStatusItem {
    pub path: String,
    pub item_status: String,
    pub prop_status: String,
    pub wc_locked: bool,
}

impl SvnStatusItem {
    pub fn badge_text(&self) -> &'static str {
        match self.item_status.as_str() {
            "modified" => "M",
            "added" => "A",
            "deleted" => "D",
            "replaced" => "R",
            "unversioned" => "?",
            "missing" => "!",
            "conflicted" => "C",
            "obstructed" => "!",
            _ => {
                if self.prop_status == "modified" {
                    "M"
                } else {
                    ""
                }
            }
        }
    }

    pub fn badge_color(&self) -> &'static str {
        match self.item_status.as_str() {
            "added" => "#4CAF50",
            "deleted" => "#F44336",
            "replaced" => "#2196F3",
            "unversioned" => "#9E9E9E",
            "conflicted" | "missing" | "obstructed" => "#FF5722",
            _ => "#E2B714",
        }
    }

    pub fn badge_tone(&self) -> &'static str {
        match self.item_status.as_str() {
            "added" => "success",
            "deleted" | "conflicted" | "missing" | "obstructed" => "danger",
            "replaced" => "accent",
            "unversioned" => "neutral",
            _ => "warning",
        }
    }

    pub fn is_conflicted(&self) -> bool {
        self.item_status == "conflicted"
    }

    pub fn is_unversioned(&self) -> bool {
        self.item_status == "unversioned"
    }

    pub fn can_revert(&self) -> bool {
        !self.is_unversioned()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SvnLogPath {
    pub action: String,
    pub path: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SvnLogEntry {
    pub revision: String,
    pub author: String,
    pub date: String,
    pub message: String,
    pub paths: Vec<SvnLogPath>,
}

pub enum SvnExecError {
    NotFound(String),
    Failed(String),
}

impl SvnExecError {
    pub fn message(&self) -> &str {
        match self {
            SvnExecError::NotFound(m) | SvnExecError::Failed(m) => m,
        }
    }

    pub fn is_not_found(&self) -> bool {
        matches!(self, SvnExecError::NotFound(_))
    }
}

pub fn detect_svn_version() -> Option<String> {
    let res = host::process_exec("svn", &["--version", "--quiet"], None, Some(5)).ok()?;
    if res.not_found || res.exit_code != 0 {
        return None;
    }
    let ver = res.stdout.trim();
    if ver.is_empty() {
        None
    } else {
        Some(ver.to_string())
    }
}

pub fn run_svn(args: &[&str], cwd: &str, timeout: Option<i32>) -> Result<String, SvnExecError> {
    let mut full_args = Vec::with_capacity(args.len() + 1);
    full_args.push("--non-interactive");
    full_args.extend_from_slice(args);

    let res = host::process_exec("svn", &full_args, Some(cwd), timeout)
        .map_err(SvnExecError::Failed)?;
    if res.not_found {
        return Err(SvnExecError::NotFound(res.stderr));
    }
    if res.exit_code != 0 {
        let msg = if res.stderr.trim().is_empty() {
            format!("svn 退出码 {}", res.exit_code)
        } else {
            res.stderr.trim().to_string()
        };
        return Err(SvnExecError::Failed(msg));
    }
    Ok(res.stdout)
}

pub fn fetch_info(root: &str) -> Result<SvnRepoInfo, SvnExecError> {
    let xml = run_svn(&["info", "--xml"], root, Some(15))?;
    Ok(parse_info_xml(&xml))
}

pub fn fetch_status(root: &str) -> Result<Vec<SvnStatusItem>, SvnExecError> {
    let xml = run_svn(&["status", "--xml"], root, Some(20))?;
    Ok(parse_status_xml(&xml))
}

pub fn fetch_diff(root: &str, target: Option<&str>) -> Result<String, SvnExecError> {
    match target {
        Some(path) if !path.is_empty() && path != "." => run_svn(&["diff", path], root, Some(20)),
        _ => run_svn(&["diff"], root, Some(20)),
    }
}

pub fn fetch_revision_diff(
    root: &str,
    revision: &str,
    target: Option<&str>,
) -> Result<String, SvnExecError> {
    let rev = revision.trim_start_matches('r');
    match target {
        Some(path) if !path.is_empty() && path != "." => {
            run_svn(&["diff", "-c", rev, path], root, Some(25))
        }
        _ => run_svn(&["diff", "-c", rev], root, Some(25)),
    }
}

pub fn fetch_log(
    root: &str,
    target: Option<&str>,
    limit: usize,
) -> Result<Vec<SvnLogEntry>, SvnExecError> {
    let lim = limit.clamp(1, 200).to_string();
    // Use HEAD:1 so commits made in this working copy appear immediately without waiting for `svn update`.
    let xml = match target {
        Some(path) if !path.is_empty() && path != "." => {
            run_svn(&["log", "-r", "HEAD:1", "--xml", "-v", "-l", &lim, path], root, Some(30))?
        }
        _ => run_svn(&["log", "-r", "HEAD:1", "--xml", "-v", "-l", &lim], root, Some(30))?,
    };
    Ok(parse_log_xml(&xml))
}

pub fn svn_add(root: &str, paths: &[&str]) -> Result<String, SvnExecError> {
    let mut args = vec!["add", "--force"];
    args.extend_from_slice(paths);
    run_svn(&args, root, Some(25))
}

pub fn svn_revert(root: &str, paths: &[&str]) -> Result<String, SvnExecError> {
    let mut args = vec!["revert", "-R"];
    args.extend_from_slice(paths);
    run_svn(&args, root, Some(25))
}

pub fn svn_resolve_working(root: &str, paths: &[&str]) -> Result<String, SvnExecError> {
    let mut args = vec!["resolve", "--accept", "working"];
    args.extend_from_slice(paths);
    run_svn(&args, root, Some(25))
}

pub fn svn_update(root: &str) -> Result<String, SvnExecError> {
    run_svn(&["update"], root, Some(60))
}

pub fn svn_cleanup(root: &str) -> Result<String, SvnExecError> {
    run_svn(&["cleanup"], root, Some(30))
}

pub fn svn_commit(root: &str, message: &str, paths: &[&str]) -> Result<String, SvnExecError> {
    let mut args = vec!["commit", "-m", message];
    args.extend_from_slice(paths);
    run_svn(&args, root, Some(60))
}

// ── Zero-dependency lightweight XML parsers for `svn --xml` outputs ─────────

pub fn parse_info_xml(xml: &str) -> SvnRepoInfo {
    let revision = extract_attr_in_tag(xml, "<entry", "revision").unwrap_or_default();
    let url = extract_tag_text(xml, "url").unwrap_or_default();
    let relative_url = extract_tag_text(xml, "relative-url").unwrap_or_default();
    let root_url = extract_tag_text(xml, "root").unwrap_or_default();
    SvnRepoInfo {
        url: xml_unescape(&url),
        relative_url: xml_unescape(&relative_url),
        revision: xml_unescape(&revision),
        root_url: xml_unescape(&root_url),
    }
}

pub fn parse_status_xml(xml: &str) -> Vec<SvnStatusItem> {
    let mut items = Vec::new();
    let mut cursor = xml;
    while let Some(pos) = cursor.find("<entry") {
        cursor = &cursor[pos..];
        let Some(end_pos) = cursor.find("</entry>") else {
            break;
        };
        let block = &cursor[..end_pos + "</entry>".len()];
        cursor = &cursor[end_pos + "</entry>".len()..];

        let raw_path = extract_attr_in_tag(block, "<entry", "path").unwrap_or_default();
        let path = xml_unescape(&raw_path).replace('\\', "/");
        if path.is_empty() {
            continue;
        }
        let item_status = extract_attr_in_tag(block, "<wc-status", "item").unwrap_or_default();
        let prop_status = extract_attr_in_tag(block, "<wc-status", "props").unwrap_or_default();
        let wc_locked = extract_attr_in_tag(block, "<wc-status", "wc-locked")
            .map(|v| v == "true")
            .unwrap_or(false);

        if item_status == "normal" && prop_status != "modified" && !wc_locked {
            continue;
        }
        if item_status == "external" || item_status == "ignored" {
            continue;
        }
        items.push(SvnStatusItem {
            path,
            item_status,
            prop_status,
            wc_locked,
        });
    }
    items
}

pub fn parse_log_xml(xml: &str) -> Vec<SvnLogEntry> {
    let mut entries = Vec::new();
    let mut cursor = xml;
    while let Some(pos) = cursor.find("<logentry") {
        cursor = &cursor[pos..];
        let Some(end_pos) = cursor.find("</logentry>") else {
            break;
        };
        let block = &cursor[..end_pos + "</logentry>".len()];
        cursor = &cursor[end_pos + "</logentry>".len()..];

        let revision = extract_attr_in_tag(block, "<logentry", "revision").unwrap_or_default();
        let author = xml_unescape(&extract_tag_text(block, "author").unwrap_or_default());
        let date = xml_unescape(&extract_tag_text(block, "date").unwrap_or_default());
        let message = xml_unescape(&extract_tag_text(block, "msg").unwrap_or_default());

        let mut paths = Vec::new();
        let mut pcursor = block;
        while let Some(ppos) = pcursor.find("<path") {
            pcursor = &pcursor[ppos..];
            let Some(gt) = pcursor.find('>') else {
                break;
            };
            let open_tag = &pcursor[..gt + 1];
            let rest = &pcursor[gt + 1..];
            let Some(close) = rest.find("</path>") else {
                break;
            };
            let action = extract_attr(open_tag, "action").unwrap_or_else(|| "M".into());
            let text = xml_unescape(rest[..close].trim());
            if !text.is_empty() {
                paths.push(SvnLogPath { action, path: text });
            }
            pcursor = &rest[close + "</path>".len()..];
        }

        entries.push(SvnLogEntry {
            revision,
            author,
            date,
            message,
            paths,
        });
    }
    entries
}

fn extract_tag_text(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let start = xml.find(&open)?;
    let after = &xml[start + open.len()..];
    let gt = after.find('>')?;
    let body = &after[gt + 1..];
    let end = body.find(&close)?;
    Some(body[..end].trim().to_string())
}

fn extract_attr_in_tag(xml: &str, tag_prefix: &str, attr: &str) -> Option<String> {
    let start = xml.find(tag_prefix)?;
    let slice = &xml[start..];
    let gt = slice.find('>')?;
    extract_attr(&slice[..gt + 1], attr)
}

fn extract_attr(tag: &str, attr: &str) -> Option<String> {
    let pat = format!("{attr}=\"");
    let pos = tag.find(&pat)?;
    let rest = &tag[pos + pat.len()..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

pub fn xml_unescape(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_svn_info_xml() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<info>
  <entry kind="dir" path="." revision="412">
    <url>https://svn.example.com/repo/trunk</url>
    <relative-url>^/trunk</relative-url>
    <repository><root>https://svn.example.com/repo</root></repository>
  </entry>
</info>"#;
        let info = parse_info_xml(xml);
        assert_eq!(info.revision, "412");
        assert_eq!(info.relative_url, "^/trunk");
        assert_eq!(info.url, "https://svn.example.com/repo/trunk");
    }

    #[test]
    fn parses_svn_status_xml_and_maps_badges() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<status><target path=".">
  <entry path="src/main.rs"><wc-status item="modified" props="none" revision="412"/></entry>
  <entry path="docs/new &amp; guide.md"><wc-status item="added" props="none"/></entry>
  <entry path="temp.log"><wc-status item="unversioned" props="none"/></entry>
  <entry path="conflict.txt"><wc-status item="conflicted" props="none"/></entry>
  <entry path="clean.txt"><wc-status item="normal" props="none"/></entry>
</target></status>"#;
        let items = parse_status_xml(xml);
        assert_eq!(items.len(), 4);
        assert_eq!(items[0].path, "src/main.rs");
        assert_eq!(items[0].badge_text(), "M");
        assert_eq!(items[1].path, "docs/new & guide.md");
        assert_eq!(items[1].badge_text(), "A");
        assert_eq!(items[2].badge_text(), "?");
        assert!(items[3].is_conflicted());
        assert_eq!(items[3].badge_text(), "C");
    }

    #[test]
    fn parses_svn_log_xml_with_paths() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<log>
  <logentry revision="412">
    <author>alice</author>
    <date>2026-12-17T06:00:00.000000Z</date>
    <paths>
      <path action="M" kind="file">/trunk/src/main.rs</path>
      <path action="A" kind="file">/trunk/README.md</path>
    </paths>
    <msg>feat: improve &lt;ui&gt; layout</msg>
  </logentry>
</log>"#;
        let log = parse_log_xml(xml);
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].revision, "412");
        assert_eq!(log[0].author, "alice");
        assert_eq!(log[0].message, "feat: improve <ui> layout");
        assert_eq!(log[0].paths.len(), 2);
        assert_eq!(log[0].paths[0].action, "M");
    }
}
