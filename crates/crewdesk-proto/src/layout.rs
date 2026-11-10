//! Split direction shared by the pane layout tree and the grid protocol.

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Dir {
    /// side by side (left | right)
    H,
    /// stacked (top / bottom)
    V,
}
