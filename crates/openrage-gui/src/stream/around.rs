//! A map streamed around the camera (GTA V, RDR2, GTA IV): what stands
//! within a radius of it, and the low-detail stand-ins seen beyond.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use openrage_app::world::{Levels, NearField, Sight};
use rage_formats::math::Mat4;

use super::{From, Plan, Source, ready};
use crate::ModelPreview;

/// How many models that are not drawn are kept: fewer than GTA VI's, as
/// every model here comes with all of its textures.
const KEPT: usize = 400;

/// The objects within `radius` of the camera, asked for again when the
/// camera has moved a quarter of it.
pub struct Around {
    field: Box<dyn NearField>,
    radius: f32,
    /// Model names by number, and numbers by name.
    pub(super) names: Vec<String>,
    pub(super) numbers: HashMap<String, u32>,
    /// Where the field was asked last and its revision then, and what is seen from there.
    asked: Option<(([f32; 3], u64), Asked)>,
    /// The low-detail stand-ins among them, and how far away each takes over from finer ones.
    takes_over: HashMap<u32, f32>,
    /// The last picture with nothing missing, and where it was seen from: what
    /// left it stays drawn until what replaces it is loaded, so no holes open.
    settled: Option<([f32; 3], Places)>,
}

/// Models by number with their places.
type Places = HashMap<u32, Vec<Mat4>>;

/// An object seen from the camera, by the number of its model.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Object {
    model: u32,
    at: Mat4,
    /// The stand-in drawn in its stead and its kin's until all are loaded (an index into `others`).
    after: Option<usize>,
    /// For a stand-in: the finer objects drawn in its stead until it is loaded (indices into `others`).
    finer: Vec<usize>,
}

impl Object {
    #[cfg(test)]
    pub(super) fn new(model: u32, at: Mat4, after: Option<usize>, finer: Vec<usize>) -> Self {
        Self { model, at, after, finer }
    }
}

/// What is seen from a place: the models with their places, the objects
/// with what they hand over from and to, and those they hand over with.
#[derive(Default)]
struct Asked {
    places: Places,
    objects: Vec<Object>,
    others: Vec<(u32, Mat4)>,
    linked: bool,
}

impl Around {
    pub fn new(field: Box<dyn NearField>, radius: f32) -> Self {
        Self {
            field,
            radius,
            names: Vec::new(),
            numbers: HashMap::new(),
            asked: None,
            takes_over: HashMap::new(),
            settled: None,
        }
    }

    /// The number of a model's name.
    fn number(&mut self, name: String) -> u32 {
        if let Some(&n) = self.numbers.get(&name) {
            return n;
        }
        let n = self.names.len() as u32;
        self.names.push(name.clone());
        self.numbers.insert(name, n);
        n
    }

    /// The models near `eye` with their places, and the low-detail ones seen beyond.
    fn ask(&mut self, eye: [f32; 3]) -> Asked {
        let Sight { objects, others, linked } = self.field.sight(eye, self.radius);
        let mut asked = Asked { linked, ..Asked::default() };
        self.takes_over.clear();
        for seen in objects {
            let model = self.number(seen.name);
            asked.places.entry(model).or_default().push(seen.at);
            if let Some(from) = seen.takes_over {
                let reach = self.takes_over.entry(model).or_insert(0.0);
                *reach = reach.max(from);
            }
            asked.objects.push(Object { model, at: seen.at, after: seen.after, finer: seen.finer });
        }
        asked.others = others.into_iter().map(|(name, at)| (self.number(name), at)).collect();
        asked
    }
}

/// What to draw of what is seen, where the objects tell what they hand over
/// from and to: as in the game, a stand-in and the finer objects it stands
/// in for are never drawn together, and a stand-in that has handed over
/// stays until all of those are loaded (as GTA VI's levels of detail do);
/// a stand-in not loaded yet leaves the finer ones it took over from drawn.
/// Only what is loaded is drawn; what cannot be loaded does not hold back
/// the others.
pub(super) fn linked_draw(
    objects: &[Object],
    others: &[(u32, Mat4)],
    loaded: &dyn Fn(u32) -> bool,
    failed: &dyn Fn(u32) -> bool,
) -> Places {
    let waits = |m: u32| !loaded(m) && !failed(m);
    // The stand-ins that stay: some of what they handed over to is still loading.
    let staying: HashSet<usize> = objects
        .iter()
        .filter(|o| waits(o.model))
        .filter_map(|o| o.after)
        .filter(|c| others.get(*c).is_some_and(|(m, _)| loaded(*m)))
        .collect();
    let mut draw = Places::new();
    let mut put = |(m, at): (u32, Mat4)| draw.entry(m).or_default().push(at);
    for o in objects {
        if loaded(o.model) {
            if o.after.is_none_or(|c| !staying.contains(&c)) {
                put((o.model, o.at));
            }
        } else if waits(o.model) {
            o.finer.iter().filter_map(|f| others.get(*f)).filter(|(m, _)| loaded(*m)).for_each(|f| put(*f));
        }
    }
    staying.iter().filter_map(|c| others.get(*c)).for_each(|c| put(*c));
    draw
}

/// How far the nearest of the places is from `eye` (squared).
fn nearest(eye: &[f32; 3], places: &[Mat4]) -> f32 {
    places.iter().map(|t| (0..3).map(|k| (t[12 + k] - eye[k]).powi(2)).sum::<f32>()).fold(f32::MAX, f32::min)
}

fn distance(a: &[f32; 3], b: &[f32; 3]) -> f32 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt()
}

/// Adds the models of the settled picture that are not wanted here any more:
/// a stand-in stays until the detail it hands over to is there, and the other way round.
fn hold(draw: &mut Places, settled: &Places, places: &Places, loaded: &dyn Fn(u32) -> bool) {
    for (m, at) in settled {
        if !places.contains_key(m) && loaded(*m) {
            draw.insert(*m, at.clone());
        }
    }
}

impl Source for Around {
    fn step(&self) -> f32 {
        self.radius / 4.0
    }

    fn kept(&self) -> usize {
        KEPT
    }

    fn plan(&mut self, (eye, _): &From, loaded: &dyn Fn(u32) -> bool, failed: &dyn Fn(u32) -> bool) -> Plan {
        // Rounds that load more from the same place do not ask again.
        let now = (*eye, self.field.revision());
        if self.asked.as_ref().is_none_or(|(then, _)| *then != now) {
            let asked = self.ask(*eye);
            self.asked = Some((now, asked));
        }
        let Some((_, asked)) = &self.asked else { return Plan::default() };
        let places = &asked.places;
        // The ground first, then the nearest; a stand-in by how far beyond where it takes over
        // it is, so that distant land comes before the small things near it.
        let above = |m: u32| !self.names.get(m as usize).is_some_and(|n| self.field.is_ground(n));
        let ahead = |m: u32, at: &[Mat4]| nearest(eye, at).sqrt() - self.takes_over.get(&m).copied().unwrap_or(0.0);
        let mut wanted: Vec<(bool, f32, u32)> = places
            .iter()
            .filter(|(m, _)| !loaded(**m) && !failed(**m))
            .map(|(m, at)| (above(*m), ahead(*m, at), *m))
            .collect();
        wanted.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
        let mut draw: HashMap<u32, Vec<Mat4>> = match asked.linked {
            true => linked_draw(&asked.objects, &asked.others, loaded, failed),
            false => places.iter().filter(|(m, _)| loaded(**m)).map(|(m, at)| (*m, at.clone())).collect(),
        };
        wanted.truncate(self.field.most().saturating_sub(draw.len()));
        // Where the objects tell what they hand over, what is replaced waits for its replacement
        // by itself; elsewhere the last picture with nothing missing is held a while.
        let unlinked = !asked.linked;
        if unlinked && wanted.is_empty() {
            self.settled = Some((*eye, draw.clone()));
        } else if unlinked
            && let Some((seen, before)) = &self.settled
            && distance(seen, eye) <= self.radius / 2.0
        {
            hold(&mut draw, before, places, loaded);
        }
        Plan { draw, wanted: wanted.into_iter().map(|(_, _, m)| m).collect(), more: false, ..Plan::default() }
    }

    fn load(&self, models: &[u32]) -> Vec<(u32, Arc<ModelPreview>)> {
        let names: Vec<String> = models.iter().filter_map(|m| self.names.get(*m as usize).cloned()).collect();
        if names.is_empty() {
            return Vec::new();
        }
        let loaded = self.field.load(&names);
        ready(loaded.into_iter().filter_map(|(name, model)| Some((*self.numbers.get(&name)?, name, model))).collect())
    }

    fn set_levels(&mut self, levels: Levels) {
        self.field.set_levels(levels);
        // Asked again; the picture before showed other levels and is not held.
        (self.asked, self.settled) = (None, None);
    }
}
