//! The drawing thread behind the pictures of the editor's pages: the storyboard's scene
//! stills, the components' card stills and the component player. Each has a thread of its
//! own with a [`FrameDrawer`] of its own, so a page opens at once and a picture comes when it
//! is drawn; a document change never waits for them.
//!
//! Jobs that pile up while a picture is drawn are thinned out: of the jobs with the same key
//! only the newest is drawn, the others are handed back as [`Turn::Replaced`].

use std::sync::mpsc::{Sender, channel};

use motioon_media::{FrameDrawer, PixelOrder};

/// What the thread does with a job.
pub enum Turn<J> {
    Draw(J),
    /// A newer job with the same key came before it was drawn.
    Replaced(J),
}

/// Starts a drawing thread named `name`. `key` says which jobs replace each other; `work` is
/// called with every job in turn, with the thread's drawer (its pixels in GPUI's BGRA), and
/// returns `false` when whoever takes the pictures is gone, which ends the thread.
pub fn spawn<J, K>(
    name: &str,
    key: impl Fn(&J) -> K + Send + 'static,
    mut work: impl FnMut(&mut FrameDrawer, Turn<J>) -> bool + Send + 'static,
) -> Sender<J>
where
    J: Send + 'static,
    K: PartialEq,
{
    let (jobs, rx) = channel::<J>();
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let mut drawer = FrameDrawer::new(PixelOrder::Bgra);
            while let Ok(first) = rx.recv() {
                let mut latest: Vec<J> = Vec::new();
                for job in std::iter::once(first).chain(rx.try_iter()) {
                    match latest.iter_mut().find(|j| key(j) == key(&job)) {
                        Some(old) => {
                            let stale = std::mem::replace(old, job);
                            if !work(&mut drawer, Turn::Replaced(stale)) {
                                return;
                            }
                        }
                        None => latest.push(job),
                    }
                }
                for job in latest {
                    if !work(&mut drawer, Turn::Draw(job)) {
                        return;
                    }
                }
            }
        })
        .expect("a drawing thread starts");
    jobs
}
