use std::collections::HashMap;
use std::time::Duration;

use reqwest::Url;

use super::types::Thumbnails;
use super::{Client, csv, endpoints, valid_ids};
use crate::error::Result;

const HEADSHOT_RETRIES: u32 = 5;
#[cfg(not(test))]
const HEADSHOT_STEP: Duration = Duration::from_millis(500);
#[cfg(test)]
const HEADSHOT_STEP: Duration = Duration::from_millis(1);

impl Client {
    pub async fn headshots(&self, user_ids: &[i64]) -> Result<HashMap<i64, String>> {
        let mut out = HashMap::new();
        for chunk in valid_ids(user_ids).chunks(100) {
            let mut pending = chunk.to_vec();
            for retry in 0..=HEADSHOT_RETRIES {
                if retry > 0 {
                    tokio::time::sleep(HEADSHOT_STEP * retry).await;
                }
                let url = endpoints::fill(endpoints::HEADSHOTS, csv(&pending));
                let page: Thumbnails = match self.get(endpoints::HEADSHOTS, &url, 0, None).await {
                    Ok(p) => p,
                    Err(e) if retry > 0 => {
                        log::debug!("headshots: retry {retry} for {} pending id(s) failed: {e}", pending.len());
                        break;
                    }
                    Err(e) => return Err(e),
                };
                pending = sort_thumbnails(page, &mut out);
                if pending.is_empty() {
                    break;
                }
            }
        }
        Ok(out)
    }

    pub async fn game_icons(&self, universe_ids: &[i64]) -> (HashMap<i64, String>, bool) {
        self.thumbnails(endpoints::GAME_ICONS, universe_ids).await
    }

    pub(super) async fn thumbnails(&self, route: &'static str, ids: &[i64]) -> (HashMap<i64, String>, bool) {
        let mut out = HashMap::new();
        let mut complete = true;
        for chunk in valid_ids(ids).chunks(100) {
            let url = endpoints::fill(route, csv(chunk));
            match self.get(route, &url, 0, None).await {
                Ok(page) => {
                    complete &= sort_thumbnails(page, &mut out).is_empty();
                }
                Err(e) => {
                    log::debug!("icons: a call of {} failed: {e}", chunk.len());
                    complete = false;
                }
            }
        }
        (out, complete)
    }

    pub async fn place_icons(&self, place_ids: &[i64]) -> Result<HashMap<i64, String>> {
        let mut out = HashMap::new();
        for chunk in valid_ids(place_ids).chunks(100) {
            let url = endpoints::fill(endpoints::PLACE_ICONS, csv(chunk));
            sort_thumbnails(self.get(endpoints::PLACE_ICONS, &url, 0, None).await?, &mut out);
        }
        Ok(out)
    }

    pub async fn asset_thumbnails(&self, asset_ids: &[i64]) -> Result<HashMap<i64, String>> {
        let mut out = HashMap::new();
        for chunk in valid_ids(asset_ids).chunks(100) {
            let url = endpoints::fill(endpoints::ASSET_THUMBS, csv(chunk));
            sort_thumbnails(self.get(endpoints::ASSET_THUMBS, &url, 0, None).await?, &mut out);
        }
        Ok(out)
    }
}

pub(super) fn sort_thumbnails(page: Thumbnails, out: &mut HashMap<i64, String>) -> Vec<i64> {
    let mut pending = Vec::new();
    for t in page.data {
        match (t.state.as_str(), t.image_url) {
            ("Completed", Some(url)) if is_rbxcdn(&url) => {
                out.insert(t.target_id, url);
            }
            ("Pending", _) => pending.push(t.target_id),
            (state, _) => {
                log::debug!("thumbnail for {} dropped ({:?})", t.target_id, state.chars().take(64).collect::<String>())
            }
        }
    }
    pending
}

pub(super) fn is_rbxcdn(url: &str) -> bool {
    Url::parse(url).is_ok_and(|u| u.scheme() == "https" && u.host_str().is_some_and(|h| h.ends_with(".rbxcdn.com")))
}
