use std::{ops::Range, sync::Arc};

use shobui::{Font, paragraph::Paragraph};

use crate::native::{Fit, Kind, Tone};

pub type NodeId = u32;
pub const ROOT: NodeId = 0;

pub enum Mutation<P = Prop> {
    Create(NodeId, Kind),
    Forget(NodeId),
    Insert(NodeId, NodeId, usize),
    Remove(NodeId, usize),
    Set(NodeId, P),
}

pub enum Prop {
    Text(String),
    FontSize(f32),
    Font(Option<Arc<Font>>),
    LineHeight(Option<f32>),
    MaxLines(Option<usize>),
    Image(Option<String>),
    ImageWidth(Option<f32>),
    ImageHeight(f32),
    ImageFit(Fit),
    Alt(String),
    Tone(Tone),
    List(usize, f32),
    ScrollHeight(f32),
    Scrollbar(bool),
    SmoothWheel(bool),
    WheelLineHeight(f32),
    Layout(Box<taffy::Style>),
}

pub enum PaintProp {
    #[cfg(test)]
    Text(String),
    Tone(Tone),
    Image(Option<String>),
    ImageFit(Fit),
    List(usize, f32),
    Scrollbar(bool),
    SmoothWheel(bool),
    WheelLineHeight(f32),
}

pub struct ListRange {
    pub id: NodeId,
    pub rows: Range<usize>,
}

pub enum Input {
    Click(NodeId),
    Ranges(Vec<ListRange>),
    Resize(f32),
}

#[derive(Clone, Copy, Default, PartialEq)]
pub struct Geometry {
    pub frame: [f32; 4],
    pub padding: [f32; 4],
    pub content_height: f32,
    pub ordered: bool,
}

pub struct PreparedText {
    pub font: Arc<Font>,
    pub size: f32,
    pub paragraph: Arc<Paragraph>,
}

#[derive(Default)]
pub struct MountBatch {
    pub ops: Vec<Mutation<PaintProp>>,
    pub ranges: Vec<ListRange>,
    pub frames: Vec<(NodeId, Geometry)>,
    pub text: Vec<(NodeId, PreparedText)>,
}
