//! Entity parent/child hierarchy.
//!
//! Rust port of `src/ecs/entity_hierarchy.c`. Entity IDs are `u64`, and the
//! value `0` is reserved and means "no entity", matching the C original.
//!
//! Differences from the C version, all deliberate:
//! * Storage is a `HashMap` keyed by the full ID. The C version used a fixed
//!   4096-slot table indexed by `id % 4096`, so two live entities could collide.
//! * Every mutating operation validates first and only then changes state, so
//!   a rejected `set_parent` leaves the hierarchy untouched. The C version could
//!   detach a child from its old parent before discovering the new parent was full.
//! * Invalid requests return `Err` instead of logging and returning silently.

use std::collections::HashMap;

use thiserror::Error;

/// Opaque entity identifier. `0` is reserved and never a valid entity.
pub type EntityId = u64;

/// Maximum number of direct children a single entity may have (as in the C code).
pub const MAX_CHILDREN_PER_ENTITY: usize = 32;

/// Errors returned by hierarchy mutations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum HierarchyError {
    /// The ID `0` was passed where a real entity is required.
    #[error("entity id 0 is reserved and cannot be used")]
    InvalidEntity,
    /// An entity was asked to become its own parent.
    #[error("entity {0} cannot be its own parent")]
    SelfParent(EntityId),
    /// The requested parent is already a descendant of the child, so the link would form a cycle.
    #[error("setting parent {parent} on {child} would create a cycle")]
    Cycle { child: EntityId, parent: EntityId },
    /// The parent already holds `MAX_CHILDREN_PER_ENTITY` children.
    #[error("parent {0} already has the maximum number of children")]
    ChildLimit(EntityId),
}

#[derive(Debug, Default, Clone)]
struct Node {
    parent: Option<EntityId>,
    children: Vec<EntityId>,
}

/// A forest of entities linked by parent/child relationships.
#[derive(Debug, Default, Clone)]
pub struct Hierarchy {
    nodes: HashMap<EntityId, Node>,
}

impl Hierarchy {
    /// Creates an empty hierarchy.
    pub fn new() -> Self {
        Self::default()
    }

    /// Makes `child` a child of `parent`, detaching it from any previous parent.
    ///
    /// Both entities are tracked after a successful call. On error nothing changes.
    pub fn set_parent(&mut self, child: EntityId, parent: EntityId) -> Result<(), HierarchyError> {
        if child == 0 || parent == 0 {
            return Err(HierarchyError::InvalidEntity);
        }
        if child == parent {
            return Err(HierarchyError::SelfParent(child));
        }
        if self.is_ancestor_of(child, parent) {
            return Err(HierarchyError::Cycle { child, parent });
        }
        // Check the limit against the new parent before touching the old one.
        let parent_children = self.nodes.get(&parent).map_or(0, |n| n.children.len());
        if parent_children >= MAX_CHILDREN_PER_ENTITY {
            return Err(HierarchyError::ChildLimit(parent));
        }

        self.detach_from_parent(child);

        self.nodes.entry(parent).or_default().children.push(child);
        self.nodes.entry(child).or_default().parent = Some(parent);
        Ok(())
    }

    /// Returns the parent of `entity`, or `None` if it is a root or unknown.
    pub fn parent(&self, entity: EntityId) -> Option<EntityId> {
        self.nodes.get(&entity).and_then(|n| n.parent)
    }

    /// Removes `entity` from its parent. Does nothing if it has no parent.
    pub fn detach(&mut self, entity: EntityId) {
        self.detach_from_parent(entity);
    }

    /// Returns `true` if `entity` has a parent.
    pub fn has_parent(&self, entity: EntityId) -> bool {
        self.parent(entity).is_some()
    }

    /// Returns `true` if `entity` has at least one child.
    pub fn has_children(&self, entity: EntityId) -> bool {
        self.child_count(entity) > 0
    }

    /// Returns the number of direct children of `entity`.
    pub fn child_count(&self, entity: EntityId) -> usize {
        self.nodes.get(&entity).map_or(0, |n| n.children.len())
    }

    /// Returns the direct children of `entity` in insertion order (modulo removals).
    pub fn children(&self, entity: EntityId) -> &[EntityId] {
        self.nodes
            .get(&entity)
            .map_or(&[], |n| n.children.as_slice())
    }

    /// Calls `visit` on `root` and then on every descendant, depth first, parents before children.
    pub fn traverse(&self, root: EntityId, mut visit: impl FnMut(EntityId)) {
        let mut stack = vec![root];
        while let Some(current) = stack.pop() {
            visit(current);
            if let Some(node) = self.nodes.get(&current) {
                // Push in reverse so the first child is visited first.
                stack.extend(node.children.iter().rev().copied());
            }
        }
    }

    /// Returns `true` if `ancestor` appears strictly above `entity` on its parent chain.
    pub fn is_ancestor_of(&self, ancestor: EntityId, entity: EntityId) -> bool {
        let mut current = self.parent(entity);
        while let Some(p) = current {
            if p == ancestor {
                return true;
            }
            current = self.parent(p);
        }
        false
    }

    /// Returns the top-most ancestor of `entity`, or `entity` itself if it has no parent.
    pub fn root(&self, entity: EntityId) -> EntityId {
        let mut current = entity;
        while let Some(p) = self.parent(current) {
            current = p;
        }
        current
    }

    fn detach_from_parent(&mut self, entity: EntityId) {
        let Some(parent) = self.nodes.get_mut(&entity).and_then(|n| n.parent.take()) else {
            return;
        };
        if let Some(parent_node) = self.nodes.get_mut(&parent) {
            if let Some(pos) = parent_node.children.iter().position(|&c| c == entity) {
                // swap_remove matches the C original's child-removal order.
                parent_node.children.swap_remove(pos);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect(h: &Hierarchy, root: EntityId) -> Vec<EntityId> {
        let mut out = Vec::new();
        h.traverse(root, |e| out.push(e));
        out
    }

    #[test]
    fn new_hierarchy_has_no_relationships() {
        let h = Hierarchy::new();
        assert_eq!(h.parent(5), None);
        assert!(!h.has_parent(5));
        assert!(!h.has_children(5));
        assert_eq!(h.child_count(5), 0);
        assert!(h.children(5).is_empty());
        assert_eq!(h.root(5), 5);
    }

    #[test]
    fn set_parent_links_both_directions() {
        let mut h = Hierarchy::new();
        h.set_parent(2, 1).unwrap();
        assert_eq!(h.parent(2), Some(1));
        assert!(h.has_parent(2));
        assert!(h.has_children(1));
        assert_eq!(h.child_count(1), 1);
        assert_eq!(h.children(1), &[2]);
    }

    #[test]
    fn reparenting_removes_from_old_parent() {
        let mut h = Hierarchy::new();
        h.set_parent(3, 1).unwrap();
        h.set_parent(3, 2).unwrap();
        assert_eq!(h.parent(3), Some(2));
        assert_eq!(h.child_count(1), 0);
        assert_eq!(h.children(2), &[3]);
    }

    #[test]
    fn detach_clears_parent_and_child_link() {
        let mut h = Hierarchy::new();
        h.set_parent(2, 1).unwrap();
        h.detach(2);
        assert_eq!(h.parent(2), None);
        assert_eq!(h.child_count(1), 0);
        // Detaching an unparented entity is a no-op.
        h.detach(2);
        assert_eq!(h.parent(2), None);
    }

    #[test]
    fn self_parent_is_rejected() {
        let mut h = Hierarchy::new();
        assert_eq!(h.set_parent(4, 4), Err(HierarchyError::SelfParent(4)));
        assert_eq!(h.parent(4), None);
    }

    #[test]
    fn zero_id_is_rejected() {
        let mut h = Hierarchy::new();
        assert_eq!(h.set_parent(0, 1), Err(HierarchyError::InvalidEntity));
        assert_eq!(h.set_parent(1, 0), Err(HierarchyError::InvalidEntity));
    }

    #[test]
    fn cycles_are_rejected_and_state_unchanged() {
        let mut h = Hierarchy::new();
        h.set_parent(2, 1).unwrap();
        h.set_parent(3, 2).unwrap();
        // 1 is an ancestor of 3, so making 3 the parent of 1 would close a loop.
        assert_eq!(
            h.set_parent(1, 3),
            Err(HierarchyError::Cycle {
                child: 1,
                parent: 3
            })
        );
        assert_eq!(h.parent(1), None);
        assert_eq!(h.parent(3), Some(2));
    }

    #[test]
    fn ancestor_queries() {
        let mut h = Hierarchy::new();
        h.set_parent(2, 1).unwrap();
        h.set_parent(3, 2).unwrap();
        assert!(h.is_ancestor_of(1, 3));
        assert!(h.is_ancestor_of(2, 3));
        assert!(!h.is_ancestor_of(3, 1));
        assert!(!h.is_ancestor_of(3, 3));
    }

    #[test]
    fn root_walks_to_top() {
        let mut h = Hierarchy::new();
        h.set_parent(2, 1).unwrap();
        h.set_parent(3, 2).unwrap();
        assert_eq!(h.root(3), 1);
        assert_eq!(h.root(1), 1);
    }

    #[test]
    fn traverse_is_depth_first_pre_order() {
        let mut h = Hierarchy::new();
        h.set_parent(2, 1).unwrap();
        h.set_parent(3, 1).unwrap();
        h.set_parent(4, 2).unwrap();
        assert_eq!(collect(&h, 1), vec![1, 2, 4, 3]);
        // Traversing an unknown root still visits the root itself.
        assert_eq!(collect(&h, 99), vec![99]);
    }

    #[test]
    fn child_limit_is_enforced_without_side_effects() {
        let mut h = Hierarchy::new();
        for c in 2..=(MAX_CHILDREN_PER_ENTITY as u64 + 1) {
            h.set_parent(c, 1).unwrap();
        }
        assert_eq!(h.child_count(1), MAX_CHILDREN_PER_ENTITY);

        // One more child is rejected and the entity keeps its previous parent.
        let extra = MAX_CHILDREN_PER_ENTITY as u64 + 2;
        h.set_parent(extra, 2).unwrap();
        assert_eq!(h.set_parent(extra, 1), Err(HierarchyError::ChildLimit(1)));
        assert_eq!(h.parent(extra), Some(2));
        assert_eq!(h.child_count(2), 1);
    }

    #[test]
    fn large_ids_do_not_collide() {
        // 4097 % 4096 == 1, so the C table would have mapped these two IDs to one slot.
        let mut h = Hierarchy::new();
        h.set_parent(1, 10).unwrap();
        h.set_parent(4097, 20).unwrap();
        assert_eq!(h.parent(1), Some(10));
        assert_eq!(h.parent(4097), Some(20));
        assert_eq!(h.child_count(10), 1);
        assert_eq!(h.child_count(20), 1);
    }
}
