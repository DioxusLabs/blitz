//! A [`NetProvider`] which resolves resources with a [`ResourceFetcher`].

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request};

use crate::ResourceFetcher;

/// Resolves `data:` URLs itself and every other URL with the fetcher.
///
/// Requests are completed synchronously, before `fetch` returns, so that the document never
/// has a request in flight between two calls to resolve.
pub(crate) struct FetcherNetProvider {
    fetcher: Option<Arc<dyn ResourceFetcher>>,
    started: AtomicUsize,
}

impl FetcherNetProvider {
    pub(crate) fn new(fetcher: Option<Arc<dyn ResourceFetcher>>) -> Self {
        Self {
            fetcher,
            started: AtomicUsize::new(0),
        }
    }

    /// The number of requests made since the last call, resetting the count.
    pub(crate) fn take_started(&self) -> usize {
        self.started.swap(0, Ordering::Relaxed)
    }
}

impl NetProvider for FetcherNetProvider {
    fn fetch(&self, _doc_id: usize, request: Request, handler: Box<dyn NetHandler>) {
        self.started.fetch_add(1, Ordering::Relaxed);
        let url = request.url.to_string();

        let result = if request.url.scheme() == "data" {
            data_url::DataUrl::process(&url)
                .map_err(|err| err.to_string())
                .and_then(|data| data.decode_to_vec().map_err(|err| err.to_string()))
                .map(|(bytes, _fragment)| bytes)
        } else if let Some(fetcher) = &self.fetcher {
            fetcher.fetch(&url)
        } else {
            Err("no resource fetcher was provided".into())
        };

        // The handler decodes the resource, and may request further ones
        match result {
            Ok(bytes) => handler.bytes(url, Bytes::from(bytes)),
            Err(err) => handler.error(url, err),
        }
    }
}
