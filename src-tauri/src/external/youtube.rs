use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use regex::Regex;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::Path,
    sync::OnceLock,
    time::Duration,
};
use tempfile::tempdir;
use tracing::{error, info, warn};
use crate::dependencies::{DependencyManager, DependencyType};
use tauri_plugin_shell::ShellExt;
use tauri::Emitter;
use tauri_plugin_shell::process::CommandEvent;



#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoInfo {
    pub id: String,
    pub title: String,
    pub description: String,
    pub duration: Option<String>,
    pub thumbnail: String,
    pub channel_title: String,
    pub published_at: DateTime<Utc>,
    pub view_count: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResult {
    pub videos: Vec<VideoInfo>,
    pub next_page_token: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadProgress {
    pub video_id: String,
    pub status: String,
    pub progress: f32,
    pub downloaded_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
}

/// YouTube search without an API key.
///
/// Searches go to InnerTube, the endpoint youtube.com itself calls when you search; it needs no
/// key. If YouTube changes it and parsing comes back empty, search falls back to yt-dlp's
/// `ytsearch`, which Midah already ships for downloads.
pub struct YouTubeService {
    client: Client,
}

const INNERTUBE_SEARCH: &str = "https://www.youtube.com/youtubei/v1/search?prettyPrint=false";
const INNERTUBE_CLIENT_VERSION: &str = "2.20241210.01.00";
/// Search filter "Type: Video".
const VIDEOS_ONLY: &str = "EgIQAQ%3D%3D";

impl YouTubeService {
    pub fn new() -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(20))
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36")
            .build()
            .unwrap_or_default();
        Self { client }
    }

    pub fn extract_video_id(url: &str) -> Option<String> {
        let patterns = [
            r"youtube\.com/watch\?(?:.*&)?v=([a-zA-Z0-9_-]{11})",
            r"youtu\.be/([a-zA-Z0-9_-]{11})",
            r"youtube\.com/embed/([a-zA-Z0-9_-]{11})",
            r"youtube\.com/v/([a-zA-Z0-9_-]{11})",
            r"youtube\.com/shorts/([a-zA-Z0-9_-]{11})",
            r"youtube\.com/live/([a-zA-Z0-9_-]{11})",
        ];

        for pattern in &patterns {
            if let Some(captures) = Regex::new(pattern).ok().and_then(|re| re.captures(url)) {
                if let Some(video_id) = captures.get(1) {
                    return Some(video_id.as_str().to_string());
                }
            }
        }

        None
    }

    pub async fn get_video_info_by_url(&self, url: &str) -> Result<VideoInfo> {
        let video_id = Self::extract_video_id(url)
            .ok_or_else(|| anyhow::anyhow!("Could not extract video ID from URL"))?;
        self.get_video_details(&video_id).await
    }

    pub async fn search_videos(&self, query: &str, page_token: Option<&str>) -> Result<SearchResult> {
        let context = serde_json::json!({
            "client": { "clientName": "WEB", "clientVersion": INNERTUBE_CLIENT_VERSION, "hl": "en", "gl": "US" }
        });
        let body = match page_token {
            Some(token) => serde_json::json!({ "context": context, "continuation": token }),
            None => serde_json::json!({
                "context": context,
                "query": query,
                "params": urlencoding_decode(VIDEOS_ONLY),
            }),
        };
        let response = self
            .client
            .post(INNERTUBE_SEARCH)
            .header("X-YouTube-Client-Name", "1")
            .header("X-YouTube-Client-Version", INNERTUBE_CLIENT_VERSION)
            .header("Origin", "https://www.youtube.com")
            .json(&body)
            .send()
            .await
            .context("Failed to search YouTube")?;
        if !response.status().is_success() {
            return Err(anyhow::anyhow!("YouTube search failed ({})", response.status()));
        }
        let json: serde_json::Value = response.json().await?;
        Ok(parse_innertube_search(&json))
    }

    pub async fn get_video_details(&self, video_id: &str) -> Result<VideoInfo> {
        // oEmbed is public and keyless; it has no duration, which the card treats as optional.
        let watch = format!("https://www.youtube.com/watch?v={}", video_id);
        let response = self
            .client
            .get("https://www.youtube.com/oembed")
            .query(&[("url", watch.as_str()), ("format", "json")])
            .send()
            .await
            .context("Failed to get video details")?;
        if !response.status().is_success() {
            return Err(anyhow::anyhow!("Video not found or not embeddable ({})", response.status()));
        }
        let o: serde_json::Value = response.json().await?;
        Ok(VideoInfo {
            id: video_id.to_string(),
            title: o["title"].as_str().unwrap_or("").to_string(),
            description: String::new(),
            duration: None,
            thumbnail: format!("https://i.ytimg.com/vi/{}/mqdefault.jpg", video_id),
            channel_title: o["author_name"].as_str().unwrap_or("").to_string(),
            published_at: Utc::now(),
            view_count: None,
        })
    }

    /// Fallback search through yt-dlp. No paging.
    pub async fn search_with_ytdlp(&self, app: &tauri::AppHandle, query: &str, max_results: u32) -> Result<SearchResult> {
        let dep_manager = DependencyManager::new().context("Failed to initialize dependency manager")?;
        let yt_dlp_path = dep_manager.ensure_dependency(app, DependencyType::YtDlp).await?;
        let target = format!("ytsearch{}:{}", max_results.clamp(1, 50), query);
        let path = yt_dlp_path.to_string_lossy().to_string();
        let out = crate::external::shell::call_shell_process(
            app,
            &path,
            &["--flat-playlist", "--dump-single-json", "--no-warnings", &target],
            None,
            60,
        )
        .await
        .map_err(|e| anyhow::anyhow!(e))?;
        let json: serde_json::Value = serde_json::from_str(&out.stdout).context("yt-dlp gave no results")?;
        let videos = json["entries"]
            .as_array()
            .map(|entries| {
                entries
                    .iter()
                    .filter_map(|e| {
                        let id = e["id"].as_str()?.to_string();
                        Some(VideoInfo {
                            title: e["title"].as_str().unwrap_or("").to_string(),
                            description: e["description"].as_str().unwrap_or("").to_string(),
                            duration: e["duration"].as_f64().map(|d| format_seconds(d as u64)),
                            thumbnail: format!("https://i.ytimg.com/vi/{}/mqdefault.jpg", id),
                            channel_title: e["channel"].as_str().or(e["uploader"].as_str()).unwrap_or("").to_string(),
                            published_at: Utc::now(),
                            view_count: e["view_count"].as_u64(),
                            id,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(SearchResult { videos, next_page_token: None })
    }

    pub async fn download_video_with_progress(
        &self,
        app: &tauri::AppHandle,
        video_id: &str,
        output_path: &Path,
    ) -> Result<String> {
        let temp_dir = tempdir().context("Failed to create temp directory")?;
        let output_template = temp_dir.path().join("%(title)s.%(ext)s");

        let dep_manager = DependencyManager::new()
            .context("Failed to initialize dependency manager")?;
        
        let yt_dlp_path = dep_manager.ensure_dependency(app, DependencyType::YtDlp).await
            .context("Failed to ensure yt-dlp is available")?;

        let _ffmpeg_path = dep_manager.ensure_dependency(app, DependencyType::Ffmpeg).await
            .context("Failed to ensure ffmpeg is available")?;

        let video_url = format!("https://www.youtube.com/watch?v={}", video_id);
        
        info!("Starting download for video: {}", video_id);

        let initial_progress = DownloadProgress {
            video_id: video_id.to_string(),
            status: "starting".to_string(),
            progress: 0.0,
            downloaded_bytes: None,
            total_bytes: None,
        };
        let _ = app.emit("youtube-download-progress", initial_progress);

        let (mut child, _) = app
            .shell()
            .command(&yt_dlp_path)
            .args(&[
                "--extract-audio",
                "--audio-format", "mp3",
                "--audio-quality", "0",
                "--output", output_template.to_str().unwrap(),
                "--no-playlist",
                "--progress",
                "--newline",
                &video_url,
            ])
            .spawn()
            .map_err(|e| anyhow::anyhow!("Failed to spawn yt-dlp: {}", e))?;

        let init_progress = DownloadProgress {
            video_id: video_id.to_string(),
            status: "initializing".to_string(),
            progress: 0.0,
            downloaded_bytes: None,
            total_bytes: None,
        };
        let _ = app.emit("youtube-download-progress", init_progress);

        let mut has_seen_progress = false;
        let mut has_reached_100 = false;

        while let Some(event) = child.recv().await {
            match event {
                CommandEvent::Stdout(data) => {
                    if let Ok(line) = String::from_utf8(data) {
                        let line = line.trim();
                        info!("yt-dlp output: {}", line);
                        if line.contains('%') {
                            if let Some(percent_str) = line.split_whitespace().find(|s| s.ends_with('%')) {
                                if let Ok(percent) = percent_str.trim_end_matches('%').parse::<f32>() {
                                    if !has_seen_progress {
                                        has_seen_progress = true;
                                    }
                                    
                                    if percent >= 100.0 && !has_reached_100 {
                                        has_reached_100 = true;
                                    }
                                    
                                    let status = if has_reached_100 {
                                        "finalizing".to_string()
                                    } else {
                                        "downloading".to_string()
                                    };
                                    
                                    let progress_event = DownloadProgress {
                                        video_id: video_id.to_string(),
                                        status,
                                        progress: percent,
                                        downloaded_bytes: None,
                                        total_bytes: None,
                                    };
                                    let _ = app.emit("youtube-download-progress", progress_event);
                                }
                            }
                        }
                    }
                }
                CommandEvent::Stderr(data) => {
                    if let Ok(line) = String::from_utf8(data) {
                        let line = line.trim();
                        if !line.is_empty() && !line.contains("WARNING") {
                            warn!("yt-dlp stderr: {}", line);
                        }
                    }
                }
                CommandEvent::Error(e) => {
                    error!("yt-dlp error: {}", e);
                    let error_progress = DownloadProgress {
                        video_id: video_id.to_string(),
                        status: "error".to_string(),
                        progress: 0.0,
                        downloaded_bytes: None,
                        total_bytes: None,
                    };
                    let _ = app.emit("youtube-download-progress", error_progress);
                    return Err(anyhow::anyhow!("yt-dlp error: {}", e));
                }
                CommandEvent::Terminated(exit_status) => {
                    if exit_status.code != Some(0) {
                        error!("yt-dlp process failed with status: {:?}", exit_status);
                        let error_progress = DownloadProgress {
                            video_id: video_id.to_string(),
                            status: "error".to_string(),
                            progress: 0.0,
                            downloaded_bytes: None,
                            total_bytes: None,
                        };
                        let _ = app.emit("youtube-download-progress", error_progress);
                        return Err(anyhow::anyhow!("yt-dlp process failed"));
                    }
                    break;
                }
                _ => {}
            }
        }

        let completion_progress = DownloadProgress {
            video_id: video_id.to_string(),
            status: "processing".to_string(),
            progress: 95.0,
            downloaded_bytes: None,
            total_bytes: None,
        };
        let _ = app.emit("youtube-download-progress", completion_progress);

        let entries: Vec<_> = fs::read_dir(temp_dir.path())?
            .filter_map(|entry| entry.ok())
            .collect();

        let audio_file = entries
            .iter()
            .find(|entry| {
                entry.path()
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .map(|ext| ext == "mp3")
                    .unwrap_or(false)
            })
            .context("No audio file found after download")?;

        let final_path = output_path.join(format!("{}.mp3", video_id));
        if let Some(parent) = final_path.parent() {
            if !parent.exists() {
                fs::create_dir_all(parent).map_err(|e| anyhow::anyhow!("Failed to create output directory: {}", e))?;
            }
        }
        
        info!("Copying file to final destination: {:?}", final_path);
        
        fs::copy(&audio_file.path(), &final_path)
            .context("Failed to copy audio file to final destination")?;

        let final_progress = DownloadProgress {
            video_id: video_id.to_string(),
            status: "completed".to_string(),
            progress: 100.0,
            downloaded_bytes: None,
            total_bytes: None,
        };
        let _ = app.emit("youtube-download-progress", final_progress);

        info!("Successfully downloaded video {} to {:?}", video_id, final_path);
        Ok(final_path.to_string_lossy().to_string())
    }
}

fn urlencoding_decode(s: &str) -> String {
    s.replace("%3D", "=")
}

fn format_seconds(total: u64) -> String {
    let (h, m, sec) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 { format!("{}:{:02}:{:02}", h, m, sec) } else { format!("{}:{:02}", m, sec) }
}

fn text_of(v: &serde_json::Value) -> String {
    if let Some(s) = v["simpleText"].as_str() {
        return s.to_string();
    }
    v["runs"]
        .as_array()
        .map(|runs| runs.iter().filter_map(|r| r["text"].as_str()).collect::<String>())
        .unwrap_or_default()
}

/// "1,234,567 views" -> 1234567
fn parse_views(s: &str) -> Option<u64> {
    let digits: String = s.chars().take_while(|c| !c.is_alphabetic()).filter(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// "3 years ago" -> roughly that long before now.
fn parse_relative_date(s: &str) -> DateTime<Utc> {
    let s = s.to_lowercase();
    let n: i64 = s.split_whitespace().find_map(|w| w.parse().ok()).unwrap_or(0);
    let days = if s.contains("year") { n * 365 } else if s.contains("month") { n * 30 } else if s.contains("week") { n * 7 } else if s.contains("day") { n } else { 0 };
    let hours = if s.contains("hour") { n } else { 0 };
    let minutes = if s.contains("minute") { n } else { 0 };
    Utc::now() - chrono::Duration::days(days) - chrono::Duration::hours(hours) - chrono::Duration::minutes(minutes)
}

/// Pulls every videoRenderer and the continuation token out of a search response, wherever
/// YouTube nests them, so small layout changes don't break search.
fn parse_innertube_search(json: &serde_json::Value) -> SearchResult {
    fn walk(v: &serde_json::Value, videos: &mut Vec<VideoInfo>, token: &mut Option<String>) {
        match v {
            serde_json::Value::Object(map) => {
                if let Some(r) = map.get("videoRenderer") {
                    if let Some(id) = r["videoId"].as_str() {
                        let thumb = r["thumbnail"]["thumbnails"]
                            .as_array()
                            .and_then(|t| t.last())
                            .and_then(|t| t["url"].as_str())
                            .map(|u| u.to_string())
                            .unwrap_or_else(|| format!("https://i.ytimg.com/vi/{}/mqdefault.jpg", id));
                        let description = r["detailedMetadataSnippets"]
                            .as_array()
                            .and_then(|a| a.first())
                            .map(|d| text_of(&d["snippetText"]))
                            .unwrap_or_default();
                        let length = text_of(&r["lengthText"]);
                        videos.push(VideoInfo {
                            id: id.to_string(),
                            title: text_of(&r["title"]),
                            description,
                            duration: (!length.is_empty()).then_some(length),
                            thumbnail: thumb,
                            channel_title: text_of(&r["ownerText"]),
                            published_at: parse_relative_date(&text_of(&r["publishedTimeText"])),
                            view_count: parse_views(&text_of(&r["viewCountText"])),
                        });
                    }
                    return;
                }
                if let Some(t) = map.get("continuationCommand").and_then(|c| c["token"].as_str()) {
                    *token = Some(t.to_string());
                }
                for child in map.values() {
                    walk(child, videos, token);
                }
            }
            serde_json::Value::Array(items) => {
                for child in items {
                    walk(child, videos, token);
                }
            }
            _ => {}
        }
    }
    let mut videos = Vec::new();
    let mut token = None;
    walk(json, &mut videos, &mut token);
    SearchResult { videos, next_page_token: token }
}

static YOUTUBE_SERVICE: OnceLock<YouTubeService> = OnceLock::new();

fn get_youtube_service() -> &'static YouTubeService {
    YOUTUBE_SERVICE.get_or_init(YouTubeService::new)
}

#[tauri::command]
pub async fn search_videos(app: tauri::AppHandle, query: String, max_results: u32, page_token: Option<String>) -> Result<SearchResult, String> {
    let service = get_youtube_service();
    match service.search_videos(&query, page_token.as_deref()).await {
        Ok(r) if !r.videos.is_empty() || page_token.is_some() => Ok(r),
        Ok(_) => service.search_with_ytdlp(&app, &query, max_results).await.map_err(|e| e.to_string()),
        Err(e) => {
            warn!("YouTube search failed, trying yt-dlp: {}", e);
            if page_token.is_some() {
                return Err(e.to_string());
            }
            service.search_with_ytdlp(&app, &query, max_results).await.map_err(|e| e.to_string())
        }
    }
}

#[tauri::command]
pub async fn get_video_info(video_id: String) -> Result<VideoInfo, String> {
    get_youtube_service().get_video_details(&video_id).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn get_video_info_by_url(url: String) -> Result<VideoInfo, String> {
    get_youtube_service().get_video_info_by_url(&url).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn download_video(
    app: tauri::AppHandle,
    video_id: String,
    output_path: String
) -> Result<String, String> {
    let path = std::path::Path::new(&output_path);
    get_youtube_service()
        .download_video_with_progress(&app, &video_id, path)
        .await
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nested_video_renderers_and_token() {
        let json = serde_json::json!({
            "contents": {"twoColumnSearchResultsRenderer": {"primaryContents": {"sectionListRenderer": {"contents": [
                {"itemSectionRenderer": {"contents": [
                    {"videoRenderer": {
                        "videoId": "dQw4w9WgXcQ",
                        "title": {"runs": [{"text": "Never Gonna "}, {"text": "Give You Up"}]},
                        "lengthText": {"simpleText": "3:33"},
                        "ownerText": {"runs": [{"text": "Rick Astley"}]},
                        "viewCountText": {"simpleText": "1,700,000,000 views"},
                        "publishedTimeText": {"simpleText": "15 years ago"},
                        "thumbnail": {"thumbnails": [{"url": "a"}, {"url": "b"}]}
                    }},
                    {"adSlotRenderer": {}}
                ]}},
                {"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "NEXT"}}}}
            ]}}}}
        });
        let r = parse_innertube_search(&json);
        assert_eq!(r.videos.len(), 1);
        let v = &r.videos[0];
        assert_eq!(v.id, "dQw4w9WgXcQ");
        assert_eq!(v.title, "Never Gonna Give You Up");
        assert_eq!(v.duration.as_deref(), Some("3:33"));
        assert_eq!(v.channel_title, "Rick Astley");
        assert_eq!(v.view_count, Some(1_700_000_000));
        assert_eq!(v.thumbnail, "b");
        assert_eq!(r.next_page_token.as_deref(), Some("NEXT"));
    }

    #[test]
    fn extracts_ids_from_common_links() {
        for url in [
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://www.youtube.com/watch?feature=share&v=dQw4w9WgXcQ",
            "https://youtu.be/dQw4w9WgXcQ?t=1",
            "https://www.youtube.com/shorts/dQw4w9WgXcQ",
        ] {
            assert_eq!(YouTubeService::extract_video_id(url).as_deref(), Some("dQw4w9WgXcQ"), "{}", url);
        }
    }
}
