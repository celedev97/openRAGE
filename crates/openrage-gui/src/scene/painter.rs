//! Draws a streamed map on a thread of its own: the window stays quick while
//! a large map is put together and its picture comes back from the graphics
//! card.

use std::sync::{Arc, Condvar, Mutex};

use openrage_app::gta6::water::WaterMap;
use openrage_app::render::Camera;

use crate::gpu::{Around, Outdoors, Pixels, SceneItem};
use crate::stream::Drawn;

/// One picture to draw: all of it owned, so that another thread can draw it.
pub(super) struct Job {
    pub drawn: Arc<Drawn>,
    pub camera: Camera,
    pub outdoors: Option<Outdoors>,
    pub water: Option<Arc<WaterMap>>,
    /// See [`Around::live`].
    pub live: Option<u64>,
    /// See [`Around::studio`] and [`Around::shading`].
    pub look: (bool, crate::gpu::Shading),
    pub size: (u32, u32),
}

#[derive(Default)]
struct Next {
    job: Option<Job>,
    stop: bool,
}

/// The thread that draws; ends when this is dropped.
pub(super) struct Painter {
    next: Arc<(Mutex<Next>, Condvar)>,
}

impl Painter {
    /// `show` gets each picture, on the thread that drew it; false ends the thread.
    pub fn start(show: impl Fn(Pixels) -> bool + Send + 'static) -> Self {
        let next = Arc::new((Mutex::new(Next::default()), Condvar::new()));
        let theirs = Arc::clone(&next);
        std::thread::spawn(move || {
            let _resources = crate::gpu::ThreadResources;
            while let Some(job) = wait(&theirs) {
                if let Some(pixels) = paint(&job)
                    && !show(pixels)
                {
                    return;
                }
            }
        });
        Self { next }
    }

    /// Draws this next. A picture not yet begun is left out for it: only the
    /// newest is worth drawing.
    pub fn paint(&self, job: Job) {
        let (lock, changed) = &*self.next;
        lock.lock().unwrap_or_else(|e| e.into_inner()).job = Some(job);
        changed.notify_one();
    }
}

impl Drop for Painter {
    fn drop(&mut self) {
        let (lock, changed) = &*self.next;
        lock.lock().unwrap_or_else(|e| e.into_inner()).stop = true;
        changed.notify_one();
    }
}

/// The next picture to draw; `None` when the thread is to end.
fn wait(next: &(Mutex<Next>, Condvar)) -> Option<Job> {
    let (lock, changed) = next;
    let mut now = lock.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if now.stop {
            return None;
        }
        if let Some(job) = now.job.take() {
            return Some(job);
        }
        now = changed.wait(now).unwrap_or_else(|e| e.into_inner());
    }
}

fn paint(job: &Job) -> Option<Pixels> {
    let items: Vec<SceneItem> = job
        .drawn
        .iter()
        .flat_map(|(preview, look, places)| {
            places.iter().map(move |at| SceneItem { preview, look, model: *at, skin: None })
        })
        .collect();
    let (studio, shading) = job.look;
    let around = Around {
        outdoors: job.outdoors,
        water: job.water.as_ref(),
        live: job.live,
        studio,
        shading,
        ..Default::default()
    };
    crate::gpu::render_scene_pixels(&items, &around, &job.camera, job.size.0, job.size.1)
}
