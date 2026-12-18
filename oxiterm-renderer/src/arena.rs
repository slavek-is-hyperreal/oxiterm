//! Flat memory arena for DOM nodes.
//!
//! Replaces traditional reference-counted pointer graphs (e.g. `Rc<RefCell<Node>>`)
//! with a flat vector indexed by [`NodeId`]. This avoids memory leaks from reference
//! cycles and improves cache locality during DOM tree traversals.

use crate::document::ScriptTag;
use oxiterm_proto::dom::{Node, NodeId};
use crate::parser::tcss::StyleSheet;
use oxiterm_proto::style::RenderMode;
use std::collections::HashMap;
use std::sync::Arc;

/// The stylesheet a page was parsed with and the render mode it was applied in, kept so nodes
/// created later (generated table rows) get the same cascade as parsed ones.
#[derive(Debug, Clone)]
pub struct ArenaStyles {
    /// The page stylesheet.
    pub sheet: StyleSheet,
    /// The mode whose `@media (render: ...)` rules apply.
    pub mode: RenderMode,
}

impl ArenaStyles {
    /// The rules that apply in [`Self::mode`].
    pub fn active_rules(&self) -> Vec<&(crate::parser::tcss::Selector, Vec<crate::parser::tcss::Declaration>)> {
        crate::parser::tcss::active_rules(&self.sheet, self.mode)
    }
}

/// A memory arena managing allocation and lifecycles of DOM [`Node`] elements.
#[derive(Clone)]
pub struct NodeArena {
    nodes: Vec<Option<Node>>,
    free_list: Vec<u32>,
    scripts: Vec<ScriptTag>,
    styles: Option<Arc<ArenaStyles>>,
}

impl NodeArena {
    /// Creates a new arena with a default initial capacity.
    pub fn new() -> Self {
        Self {
            nodes: Vec::with_capacity(1024),
            free_list: Vec::new(),
            scripts: Vec::new(),
            styles: None,
        }
    }

    /// Returns parsed `<script>` tags attached to this document arena.
    pub fn scripts(&self) -> &[ScriptTag] {
        &self.scripts
    }

    /// Returns mutable access to parsed `<script>` tags attached to this arena.
    pub fn scripts_mut(&mut self) -> &mut Vec<ScriptTag> {
        &mut self.scripts
    }

    /// The stylesheet of the page this arena was parsed from, if it came from the parser.
    pub fn styles(&self) -> Option<&Arc<ArenaStyles>> {
        self.styles.as_ref()
    }

    /// Keeps the page stylesheet for nodes created after parsing.
    pub fn set_styles(&mut self, styles: ArenaStyles) {
        self.styles = Some(Arc::new(styles));
    }

    /// Returns an iterator over all active nodes along with their identifiers.
    pub fn iter(&self) -> impl Iterator<Item = (NodeId, &Node)> {
        self.nodes.iter().enumerate().filter_map(|(i, n)| {
            n.as_ref().map(|node| (NodeId(i as u32), node))
        })
    }

    /// Returns a mutable iterator over all active nodes.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (NodeId, &mut Node)> {
        self.nodes.iter_mut().enumerate().filter_map(|(i, n)| {
            n.as_mut().map(|node| (NodeId(i as u32), node))
        })
    }
}

impl Default for NodeArena {
    fn default() -> Self {
        Self::new()
    }
}

impl NodeArena {
    /// Allocates a node in the arena, reusing free slots from `free_list` if available.
    pub fn alloc(&mut self, node: Node) -> NodeId {
        if let Some(index) = self.free_list.pop() {
            self.nodes[usize::try_from(index).unwrap()] = Some(node);
            NodeId(index)
        } else {
            let index = u32::try_from(self.nodes.len()).unwrap();
            self.nodes.push(Some(node));
            NodeId(index)
        }
    }

    /// Retrieves a reference to the node at the specified ID, if active.
    pub fn get(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(usize::try_from(id.0).unwrap()).and_then(Option::as_ref)
    }

    /// Retrieves a mutable reference to the node at the specified ID, if active.
    pub fn get_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        self.nodes.get_mut(usize::try_from(id.0).unwrap()).and_then(Option::as_mut)
    }

    /// Deallocates the node at the specified ID, placing its slot back onto the free list.
    pub fn remove(&mut self, id: NodeId) {
        if let Some(node_slot) = self.nodes.get_mut(usize::try_from(id.0).unwrap()) {
            if node_slot.is_some() {
                *node_slot = None;
                self.free_list.push(id.0);
            }
        }
    }

    /// Defragments the arena by packing active nodes and updating their hierarchical pointers.
    ///
    /// Relocates active nodes to the beginning of the vector, resolving slot holes.
    /// Returns a mapping showing how old IDs were translated to new packed IDs.
    pub fn compact(&mut self) -> HashMap<NodeId, NodeId> {
        let mut remap = HashMap::new();
        let mut new_nodes = Vec::with_capacity(self.nodes.len());
        
        for (old_idx, node_opt) in self.nodes.drain(..).enumerate() {
            if let Some(node) = node_opt {
                let new_idx = u32::try_from(new_nodes.len()).unwrap();
                let old_id = NodeId(u32::try_from(old_idx).unwrap());
                let new_id = NodeId(new_idx);
                remap.insert(old_id, new_id);
                new_nodes.push(Some(node));
            }
        }

        self.nodes = new_nodes;
        self.free_list.clear();

        for node in self.nodes.iter_mut().flatten() {
            for child_id in &mut node.children {
                if let Some(&new_id) = remap.get(child_id) {
                    *child_id = new_id;
                }
            }
        }

        remap
    }

    /// Calculates the occupancy ratio of the arena (active nodes / total allocated slots).
    pub fn occupancy(&self) -> f32 {
        if self.nodes.is_empty() { return 1.0; }
        let active = self.nodes.iter().flatten().count();
        (active as f32) / (self.nodes.len() as f32)
    }
}
