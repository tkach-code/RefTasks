//! The board's tools.

use crate::app::icons::IconName;
use crate::shared::drawing::ShapeKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Select,
    Pen,
    Line,
    Arrow,
    Rectangle,
    Ellipse,
    Text,
    Eraser,
}

impl Tool {
    pub const ALL: [Tool; 8] = [
        Tool::Select,
        Tool::Pen,
        Tool::Line,
        Tool::Arrow,
        Tool::Rectangle,
        Tool::Ellipse,
        Tool::Text,
        Tool::Eraser,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Tool::Select => "Select",
            Tool::Pen => "Pen",
            Tool::Line => "Line",
            Tool::Arrow => "Arrow",
            Tool::Rectangle => "Rectangle",
            Tool::Ellipse => "Ellipse",
            Tool::Text => "Text",
            Tool::Eraser => "Eraser",
        }
    }

    pub fn icon(self) -> IconName {
        match self {
            Tool::Select => IconName::Select,
            Tool::Pen => IconName::Pen,
            Tool::Line => IconName::Line,
            Tool::Arrow => IconName::Arrow,
            Tool::Rectangle => IconName::Rectangle,
            Tool::Ellipse => IconName::Ellipse,
            Tool::Text => IconName::Text,
            Tool::Eraser => IconName::Eraser,
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Tool::Select => {
                "Click a shape to select it, drag to move it, double-click text to edit it."
            }
            Tool::Pen | Tool::Line | Tool::Arrow | Tool::Rectangle | Tool::Ellipse => {
                "Drag to draw."
            }
            Tool::Text => "Click to place text, or click text to edit it.",
            Tool::Eraser => "Drag over shapes to erase them.",
        }
    }

    /// The kind a drag with this tool draws.
    pub fn dragged_kind(self) -> Option<ShapeKind> {
        match self {
            Tool::Line => Some(ShapeKind::Line),
            Tool::Arrow => Some(ShapeKind::Arrow),
            Tool::Rectangle => Some(ShapeKind::Rectangle),
            Tool::Ellipse => Some(ShapeKind::Ellipse),
            _ => None,
        }
    }
}

/// A shape's kind as the selection announcement names it.
pub fn kind_label(kind: ShapeKind) -> &'static str {
    match kind {
        ShapeKind::Stroke => "Pen stroke",
        ShapeKind::Line => "Line",
        ShapeKind::Arrow => "Arrow",
        ShapeKind::Rectangle => "Rectangle",
        ShapeKind::Ellipse => "Ellipse",
        ShapeKind::Text => "Text",
    }
}
