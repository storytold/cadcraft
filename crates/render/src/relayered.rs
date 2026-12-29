//! The objects a change of layer properties draws otherwise.
//!
//! Turning a layer off, freezing it or giving it another colour changes the objects on it, and the
//! objects that draw a block with something on it. The rest of the drawing stays as it was.

use std::collections::{HashMap, HashSet};

use super::loops::{address, drawn_blocks};
use super::{Drawing, Entity, EntityKind};
use cadcraft_doc::{Block, Insert, Layer};

/// The layers two drawings with the same blocks have otherwise, and what is drawn with them.
pub struct Relayered<'d> {
    d: &'d Drawing,
    /// Their names in lower case.
    layers: HashSet<String>,
    /// The blocks ([`address`]) that draw something with one of them.
    blocks: HashSet<usize>,
    /// The blocks with something that may be on the layer of what draws them: an object on layer
    /// 0, or a reference with an attribute on it.
    lent: HashSet<usize>,
}

impl<'d> Relayered<'d> {
    /// `d` against `before`, whose blocks are the same.
    pub fn between(before: &Drawing, d: &'d Drawing) -> Self {
        let mut out = Relayered { d, layers: HashSet::new(), blocks: HashSet::new(), lent: HashSet::new() };
        if before.layers == d.layers {
            return out;
        }
        // By the first layer of a name, as an object finds its layer; one that isn't there draws
        // with other properties than one that is.
        for l in before.layers.iter().chain(d.layers.iter()) {
            let same = match (before.layer(&l.name), d.layer(&l.name)) {
                (Some(a), Some(b)) => draws_alike(a, b),
                _ => false,
            };
            if !same {
                out.layers.insert(l.name.to_ascii_lowercase());
            }
        }
        out.find_blocks();
        out
    }

    /// `d` with the visibility of `layers` changed.
    pub fn of(d: &'d Drawing, layers: impl IntoIterator<Item = String>) -> Self {
        let layers = layers.into_iter().map(|l| l.to_ascii_lowercase()).collect();
        let mut out = Relayered { d, layers, blocks: HashSet::new(), lent: HashSet::new() };
        out.find_blocks();
        out
    }

    /// Whether `e`, an object of a space, may take another room when the layers are shown or
    /// hidden: hidden block contents and attributes take none. That it is hidden itself doesn't
    /// count: that is for who asks for its box to check.
    pub fn resizes(&self, e: &Entity) -> bool {
        match &e.kind {
            // What is on layer 0 there is hidden with that layer.
            EntityKind::Insert(i) if self.holds("0") || self.uses_attributes(i) => true,
            EntityKind::MLeader(m) if m.block.as_ref().is_some_and(|i| self.uses_attributes(i)) => true,
            EntityKind::Table(_) | EntityKind::Unknown(_) | EntityKind::Viewport(_) => true,
            _ => self.draws_with_them(e) || (self.holds(&e.common.layer) && self.lends_its_layer(e)),
        }
    }

    /// The blocks `e` draws itself.
    fn drawn(&self, e: &Entity) -> Vec<&'d Block> {
        let mut drawn = Vec::new();
        drawn_blocks(self.d, e, &mut drawn, &mut usize::MAX.clone());
        drawn
    }

    /// Whether something in what `e` draws may be on the layer of `e`: an attribute, the frame of
    /// a clip, or what is on layer 0 in its block.
    fn lends_its_layer(&self, e: &Entity) -> bool {
        let own = |i: &Insert| !i.attribs.is_empty() || i.clip.as_ref().is_some_and(|c| c.active());
        reference(e).is_some_and(own) || self.drawn(e).iter().any(|b| self.lent.contains(&address(b)))
    }

    /// Whether a block `e` draws, at any depth, has something on the layers.
    fn draws_with_them(&self, e: &Entity) -> bool {
        self.drawn(e).iter().any(|b| self.blocks.contains(&address(b)))
    }

    pub fn is_empty(&self) -> bool {
        self.layers.is_empty()
    }

    /// Whether `e`, an object of a space, may be drawn otherwise.
    pub fn redraws(&self, e: &Entity) -> bool {
        if self.is_empty() {
            return false;
        }
        self.uses(e) || self.draws_with_them(e)
    }

    fn holds(&self, layer: &str) -> bool {
        if layer.bytes().any(|b| b.is_ascii_uppercase()) { self.layers.contains(&layer.to_ascii_lowercase()) } else { self.layers.contains(layer) }
    }

    /// Whether `e` itself, apart from the blocks it draws, is drawn with one of the layers. An
    /// object on layer 0 in a block takes the layer of the reference, which is looked at itself.
    fn uses(&self, e: &Entity) -> bool {
        self.holds(&e.common.layer)
            || match &e.kind {
                EntityKind::Insert(i) => self.uses_attributes(i),
                EntityKind::MLeader(m) => m.block.as_ref().is_some_and(|i| self.uses_attributes(i)),
                // They have contents with layers of their own.
                EntityKind::Table(_) | EntityKind::Unknown(_) | EntityKind::Viewport(_) => true,
                EntityKind::Line(_)
                | EntityKind::Point(_)
                | EntityKind::Circle(_)
                | EntityKind::Arc(_)
                | EntityKind::Ellipse(_)
                | EntityKind::LwPolyline(_)
                | EntityKind::Polyline3d(_)
                | EntityKind::Spline(_)
                | EntityKind::Helix(_)
                | EntityKind::Ray(_)
                | EntityKind::XLine(_)
                | EntityKind::Text(_)
                | EntityKind::MText(_)
                | EntityKind::AttDef(_)
                | EntityKind::Dimension(_)
                | EntityKind::MLine(_)
                | EntityKind::Leader(_)
                | EntityKind::Hatch(_)
                | EntityKind::Solid(_)
                | EntityKind::Trace(_)
                | EntityKind::Face3d(_)
                | EntityKind::PolyfaceMesh(_)
                | EntityKind::Region(_)
                | EntityKind::Image(_)
                | EntityKind::Wipeout(_)
                | EntityKind::Tolerance(_) => false,
            }
    }

    fn uses_attributes(&self, i: &Insert) -> bool {
        i.attribs.iter().any(|a| a.props.layer.as_deref().is_some_and(|l| self.holds(l)))
    }

    /// Fill `lent`, and `blocks`: those with an object that [`Self::uses`] the layers, and those that draw one
    /// of these at any depth.
    fn find_blocks(&mut self) {
        if self.is_empty() {
            return;
        }
        let mut drawn_in: HashMap<usize, Vec<usize>> = HashMap::new();
        let mut found = Vec::new();
        for b in self.d.blocks.values() {
            let mut drawn = Vec::new();
            let (mut uses, mut lent) = (false, false);
            for e in b.entities.iter() {
                uses = uses || self.uses(e);
                lent = lent || e.common.layer == "0" || reference(e).is_some_and(|i| i.attribs.iter().any(|a| a.props.layer.as_deref() == Some("0")));
                drawn_blocks(self.d, e, &mut drawn, &mut usize::MAX.clone());
            }
            if uses {
                found.push(address(b));
            }
            if lent {
                self.lent.insert(address(b));
            }
            for inner in drawn {
                drawn_in.entry(address(inner)).or_default().push(address(b));
            }
        }
        while let Some(b) = found.pop() {
            if self.blocks.insert(b) {
                found.extend(drawn_in.get(&b).into_iter().flatten());
            }
        }
    }
}

/// The block reference `e` is, or a multileader has.
fn reference(e: &Entity) -> Option<&Insert> {
    match &e.kind {
        EntityKind::Insert(i) => Some(i),
        EntityKind::MLeader(m) => m.block.as_ref(),
        _ => None,
    }
}

/// Whether an object on the screen is drawn the same with either layer.
fn draws_alike(a: &Layer, b: &Layer) -> bool {
    // Every property is named, so that a new one has to be placed here.
    let Layer { name: _, color, linetype, lineweight, on, frozen, locked, plot: _, transparency, description: _, plot_style: _, vp_freeze_new: _ } =
        a;
    *color == b.color
        && *linetype == b.linetype
        && *lineweight == b.lineweight
        && *on == b.on
        && *frozen == b.frozen
        && *locked == b.locked
        && *transparency == b.transparency
}
