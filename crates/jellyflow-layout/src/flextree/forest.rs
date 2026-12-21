use super::{NONE, dense_len};
use crate::projection::PreparedInput;
use crate::work::WorkBudget;
use crate::{LayoutError, TreeSource};
use jellyflow::{EdgeKind, GraphSource, NodeId};
use std::collections::HashMap;

#[derive(Default)]
pub(crate) struct Forest {
    pub roots: Vec<u32>,
    pub links: Vec<Branch>,
    pub(crate) indices: HashMap<NodeId, u32>,
    pub(super) parent: Vec<u32>,
    pub(super) order: Vec<u32>,
    ordered: Vec<u32>,
    sort_buffer: Vec<u32>,
    stack: Vec<u32>,
    flow_nodes: Vec<FlowNode>,
    flow_edges: Vec<FlowEdge>,
}

#[derive(Clone, Copy)]
pub(crate) struct Branch {
    pub first: u32,
    pub(super) last: u32,
    pub next: u32,
}

impl Branch {
    pub(super) const LEAF: Self = Self {
        first: NONE,
        last: NONE,
        next: NONE,
    };
}

#[derive(Clone, Copy)]
struct FlowNode {
    outgoing: u32,
    incoming: u32,
    visited: bool,
}

#[derive(Clone, Copy)]
struct FlowEdge {
    source: u32,
    target: u32,
    next_outgoing: u32,
    next_incoming: u32,
}

impl Forest {
    pub fn prepare<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        input: &PreparedInput,
        tree_source: TreeSource,
        work: &mut WorkBudget,
    ) -> Result<(), LayoutError> {
        let count = input.nodes.len();
        work.charge(count)?;
        self.indices.clear();
        self.parent.clear();
        self.parent.resize(count, NONE);
        self.links.clear();
        self.links.resize(count, Branch::LEAF);
        self.roots.clear();
        self.order.clear();
        self.ordered.clear();
        self.stack.clear();
        if count == 0 {
            return Ok(());
        }
        let limit = dense_len(count)?;
        for (index, node) in (0..limit).zip(&input.nodes) {
            self.indices.insert(node.id, index);
        }

        self.ordered.extend(0..limit);
        sort_indices(
            &mut self.ordered,
            &mut self.sort_buffer,
            |index| input.nodes[index as usize].id.as_u128(),
            work,
        )?;
        for (index, node) in input.nodes.iter().enumerate() {
            if let Some(parent) = node
                .branch_parent
                .and_then(|parent| self.indices.get(&parent))
            {
                self.parent[index] = *parent;
            }
        }
        if tree_source == TreeSource::BranchWithFlowFallback && !input.edges.is_empty() {
            self.infer_flow_parents(source, input, work)?;
        }
        sort_indices(
            &mut self.ordered,
            &mut self.sort_buffer,
            |index| u128::from((input.nodes[index as usize].sibling_order as u64) ^ (1 << 63)),
            work,
        )?;
        for &child in &self.ordered {
            let parent = self.parent[child as usize];
            if parent == NONE {
                self.roots.push(child);
                continue;
            }
            let siblings = &mut self.links[parent as usize];
            let last = siblings.last;
            siblings.last = child;
            if last == NONE {
                siblings.first = child;
            } else {
                self.links[last as usize].next = child;
            }
        }
        self.build_preorder(work)
    }

    fn infer_flow_parents<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        input: &PreparedInput,
        work: &mut WorkBudget,
    ) -> Result<(), LayoutError> {
        self.flow_nodes.clear();
        self.flow_nodes.resize(
            input.nodes.len(),
            FlowNode {
                outgoing: NONE,
                incoming: NONE,
                visited: false,
            },
        );
        for (index, node) in input.nodes.iter().enumerate() {
            if node.branch_parent.is_some() {
                self.flow_nodes[index].visited = true;
                let parent = self.parent[index];
                if parent != NONE {
                    self.flow_nodes[parent as usize].visited = true;
                }
            }
        }
        if self.flow_nodes.iter().all(|node| node.visited) {
            return Ok(());
        }
        self.flow_edges.clear();
        work.charge(input.edges.len())?;
        self.stack
            .extend((0..dense_len(input.edges.len())?).filter(|&index| {
                let edge = input.edges[index as usize];
                edge.kind == EdgeKind::Flow && !edge.proxied && edge.source != edge.target
            }));
        // Prepending in reverse target order gives deterministic outgoing neighbor order.
        sort_indices(
            &mut self.stack,
            &mut self.sort_buffer,
            |index| input.edges[index as usize].target.as_u128(),
            work,
        )?;
        for index in self.stack.drain(..).rev() {
            let edge = input.edges[index as usize];
            let source = self.indices[&edge.source];
            let target = self.indices[&edge.target];
            let next = dense_len(self.flow_edges.len())?;
            if next == NONE {
                return Err(LayoutError::AlgorithmFailed(
                    "layout index limit exceeded".into(),
                ));
            }
            self.flow_edges.push(FlowEdge {
                source,
                target,
                next_outgoing: self.flow_nodes[source as usize].outgoing,
                next_incoming: self.flow_nodes[target as usize].incoming,
            });
            self.flow_nodes[source as usize].outgoing = next;
            self.flow_nodes[target as usize].incoming = next;
        }
        if self.flow_edges.is_empty() {
            return Ok(());
        }
        if input.scoped && source.index_capabilities().branch_children {
            for (index, flow_node) in self.flow_nodes.iter_mut().enumerate() {
                if flow_node.visited || (flow_node.incoming == NONE && flow_node.outgoing == NONE) {
                    continue;
                }
                let mut result = Ok(());
                source.for_each_branch_child(Some(input.nodes[index].id), &mut |child| {
                    if result.is_ok() && !flow_node.visited {
                        result = work.charge(1);
                        flow_node.visited = !self.indices.contains_key(&child);
                    }
                });
                result?;
            }
        } else {
            // Authored branches still govern a component when folding hides all of a root's children.
            let mut result = Ok(());
            source.for_each_node(&mut |node| {
                if result.is_ok() {
                    result = work.charge(1);
                    if let Some(&parent) = node.branch_parent.and_then(|id| self.indices.get(&id)) {
                        self.flow_nodes[parent as usize].visited = true;
                    }
                }
            });
            result?;
        }
        self.stack.extend(
            self.ordered
                .iter()
                .copied()
                .filter(|&index| self.flow_nodes[index as usize].visited),
        );
        while let Some(index) = self.stack.pop() {
            let node = self.flow_nodes[index as usize];
            for incoming in [false, true] {
                let mut edge = if incoming {
                    node.incoming
                } else {
                    node.outgoing
                };
                while edge != NONE {
                    work.charge(1)?;
                    let link = self.flow_edges[edge as usize];
                    let neighbor = if incoming { link.source } else { link.target };
                    if !self.flow_nodes[neighbor as usize].visited {
                        self.flow_nodes[neighbor as usize].visited = true;
                        self.stack.push(neighbor);
                    }
                    edge = if incoming {
                        link.next_incoming
                    } else {
                        link.next_outgoing
                    };
                }
            }
        }
        self.fallback_parents(work)
    }

    fn fallback_parents(&mut self, work: &mut WorkBudget) -> Result<(), LayoutError> {
        for roots_only in [true, false] {
            for &start in &self.ordered {
                let node = &mut self.flow_nodes[start as usize];
                if node.visited || (roots_only && node.incoming != NONE) {
                    continue;
                }
                node.visited = true;
                self.stack.push(start);
                let mut cursor = 0;
                while let Some(&parent) = self.stack.get(cursor) {
                    cursor += 1;
                    work.charge(1)?;
                    let mut edge = self.flow_nodes[parent as usize].outgoing;
                    while edge != NONE {
                        work.charge(1)?;
                        let link = self.flow_edges[edge as usize];
                        let child = link.target;
                        if !self.flow_nodes[child as usize].visited {
                            self.flow_nodes[child as usize].visited = true;
                            self.parent[child as usize] = parent;
                            self.stack.push(child);
                        }
                        edge = link.next_outgoing;
                    }
                }
                self.stack.clear();
            }
        }
        Ok(())
    }

    fn build_preorder(&mut self, work: &mut WorkBudget) -> Result<(), LayoutError> {
        for &root in &self.roots {
            self.stack.push(root);
            while let Some(index) = self.stack.pop() {
                work.charge(1)?;
                self.order.push(index);
                let start = self.stack.len();
                self.stack
                    .extend(children(&self.links, self.links[index as usize].first));
                self.stack[start..].reverse();
            }
        }
        if self.order.len() != self.links.len() {
            return Err(LayoutError::AlgorithmFailed(
                "branch_parent contains a cycle".into(),
            ));
        }
        Ok(())
    }

    pub fn children(&self, parent: u32) -> impl Iterator<Item = u32> + '_ {
        children(&self.links, self.links[parent as usize].first)
    }

    pub fn parent(&self, node: u32) -> Option<u32> {
        let parent = self.parent[node as usize];
        (parent != NONE).then_some(parent)
    }

    pub fn components(&self) -> impl Iterator<Item = &[u32]> {
        (1..self.order.len())
            .filter(|&index| self.parent(self.order[index]).is_none())
            .chain(std::iter::once(self.order.len()))
            .scan(0, |start, end| {
                let component = &self.order[*start..end];
                *start = end;
                (!component.is_empty()).then_some(component)
            })
    }
}

/// Stable radix passes keep sorting linear even for very wide trees.
fn sort_indices(
    order: &mut Vec<u32>,
    buffer: &mut Vec<u32>,
    key: impl Fn(u32) -> u128,
    work: &mut WorkBudget,
) -> Result<(), LayoutError> {
    let Some(&first) = order.first() else {
        return Ok(());
    };
    let first = key(first);
    let differing = order
        .iter()
        .fold(0, |bits, &index| bits | (key(index) ^ first));
    for shift in (0..128).step_by(8) {
        if (differing >> shift) & 255 == 0 {
            continue;
        }
        work.charge(order.len())?;
        buffer.resize(order.len(), 0);
        let digit = |index| ((key(index) >> shift) & 255) as usize;
        let mut offsets = [0_usize; 256];
        for &index in &*order {
            offsets[digit(index)] += 1;
        }
        let mut cursor = 0;
        for offset in &mut offsets {
            let count = *offset;
            *offset = cursor;
            cursor += count;
        }
        for &index in &*order {
            let offset = &mut offsets[digit(index)];
            buffer[*offset] = index;
            *offset += 1;
        }
        std::mem::swap(order, buffer);
    }
    Ok(())
}

pub(super) fn children(links: &[Branch], first: u32) -> impl Iterator<Item = u32> + '_ {
    std::iter::successors((first != NONE).then_some(first), move |&index| {
        let next = links[index as usize].next;
        (next != NONE).then_some(next)
    })
}
