use anyhow::{ensure, Context, Result};
use reqwest::blocking::Client;
use serde::Deserialize;
use std::collections::BTreeSet;
use url::Url;

const PAGE_SIZE: usize = 100;

#[derive(Clone)]
pub struct Endpoint {
    streams: Url,
    vhosts: Url,
    playback: Url,
}

#[derive(Clone)]
pub struct Stream {
    pub id: String,
    pub label: String,
    pub session: String,
    pub url: Url,
}

#[derive(Deserialize)]
struct Listing {
    code: i32,
    streams: Vec<PublishedStream>,
}

#[derive(Deserialize)]
struct VhostListing {
    code: i32,
    vhosts: Vec<Vhost>,
}

#[derive(Deserialize)]
struct Vhost {
    id: String,
    name: String,
}

#[derive(Deserialize)]
struct PublishedStream {
    vhost: String,
    app: String,
    name: String,
    publish: Publication,
}

#[derive(Deserialize)]
struct Publication {
    active: bool,
    cid: Option<String>,
}

impl Endpoint {
    pub fn new(api: &str, playback: &str) -> Result<Self> {
        fn base(input: &str) -> Result<Url> {
            let url = Url::parse(input.trim()).context("Enter a full URL, including http://")?;
            ensure!(
                matches!(url.scheme(), "http" | "https")
                    && url.host_str().is_some()
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.path() == "/"
                    && url.query().is_none()
                    && url.fragment().is_none(),
                "Enter a server URL such as http://192.168.1.10:1985"
            );
            Ok(url)
        }

        let api = base(api)?;
        Ok(Self {
            streams: api.join("api/v1/streams/")?,
            vhosts: api.join("api/v1/vhosts/")?,
            playback: base(playback)?,
        })
    }

    pub fn discover(&self, client: &Client) -> Result<Vec<Stream>> {
        let vhosts: VhostListing = client
            .get(self.vhosts.clone())
            .send()
            .context("Could not reach the SRS API")?
            .error_for_status()?
            .json()
            .context("The SRS API did not return a vhost list")?;
        ensure!(vhosts.code == 0, "SRS API error {}", vhosts.code);
        let Some(vhost) = vhosts
            .vhosts
            .into_iter()
            .find(|host| host.name == "__defaultVhost__")
        else {
            return Ok(Vec::new());
        };
        let mut streams = Vec::new();
        let mut listed = BTreeSet::new();
        for start in (0..10000).step_by(PAGE_SIZE) {
            let listing: Listing = client
                .get(self.streams.clone())
                .query(&[("start", start), ("count", PAGE_SIZE)])
                .send()
                .context("Could not reach the SRS API")?
                .error_for_status()?
                .json()
                .context("The SRS API did not return a stream list")?;
            ensure!(listing.code == 0, "SRS API error {}", listing.code);

            let count = listing.streams.len();
            for entry in listing.streams {
                let id = serde_json::to_string(&(&entry.app, &entry.name))?;
                if entry.publish.active && entry.vhost == vhost.id && listed.insert(id.clone()) {
                    let mut url = self.playback.clone();
                    url.path_segments_mut()
                        .expect("validated HTTP base URL")
                        .pop_if_empty()
                        .extend([&entry.app, &format!("{}.flv", entry.name)]);
                    streams.push(Stream {
                        id,
                        label: format!("{}/{}", entry.app, entry.name),
                        session: format!("{}:{}", vhost.id, entry.publish.cid.unwrap_or_default()),
                        url,
                    });
                }
            }
            if count < PAGE_SIZE {
                return Ok(streams);
            }
        }
        anyhow::bail!("SRS returned more than 10,000 stream entries")
    }
}
