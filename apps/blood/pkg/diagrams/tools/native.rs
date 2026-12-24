// The static scene uses only this subset of Rune's text and shape interfaces.
extern crate self as rune;
mod canvas;
mod chart;
mod color;
mod error;
mod graph;
mod header;
mod layout;
mod parser;
mod rune_motion;
mod sequence;
mod sheet;
mod steady_mem;
mod style;
mod syntax;
use canvas::{Scene, Op};
use canvas::model::Hover;
use color::{Color, oklch};
use error::MermaidError;
use parser::{Diagram, Parsed, try_parse_with};
use sheet::*;
use style::*;
use syntax::*;

#[derive(Clone, Copy, Debug, PartialEq, Hash)]
enum Align { Start, Center, End }
#[derive(Clone, Copy, Debug, PartialEq)]
enum LineCap { Round, Butt }
#[derive(Clone, Copy, Debug, PartialEq)]
struct TextStyle { size:f32, weight:f32, line_height:f32, italic:bool }
impl std::hash::Hash for TextStyle {
    fn hash<H:std::hash::Hasher>(&self, h:&mut H) {
        [self.size,self.weight,self.line_height].map(f32::to_bits).hash(h);
    }
}
struct Span { start:usize, end:usize, size:f32, bg:Option<Color>, bg_pad:f32 }
impl Span {
    fn new(start:usize,end:usize)->Self { Self {start,end,size:0.,bg:None,bg_pad:0.} }
    fn mono(self)->Self {self}
    fn size(self,size:f32)->Self {Self {size,..self}}
}
mod shape {
    #[derive(Clone,Copy,PartialEq,Debug,Hash)]
    pub struct PathBudget;
    #[derive(Clone)]
    pub enum DiagramPathSpec {}
    impl DiagramPathSpec {
        pub fn bounds(&self)->Option<[f32;4]> {match *self {}}
    }
}
#[derive(Clone,Debug,PartialEq,Default)]
struct Shape(Vec<Op>);
impl Shape {
    fn new()->Self { Self::default() }
    fn fill(mut self,p:Vec<[f32;2]>,c:Color)->Self {self.0.push(Op::Fill(p,c));self}
    fn stroke_with(mut self,points:Vec<[f32;2]>,closed:bool,width:f32,cap:LineCap,color:Color)->Self {
        self.0.push(Op::Stroke{points,closed,width,cap,color});self
    }
    fn fill_diagram_path_at(self,path:shape::DiagramPathSpec,_:[f32;2],_:Color,_:shape::PathBudget)->Self {match path {}}
    fn view_box(self,_:f32,_:f32)->Self {self}
}

mod text {
    use super::*;
    pub fn measure(s:&str, _: &[Span], font:TextStyle, wrap:Option<f32>)->(f32,f32) {
        let unit = font.size * 6.0 / 13.0;
        let width = wrap.map(|w|(w/unit).floor().max(1.) as usize).unwrap_or(usize::MAX);
        let mut rows = 0;
        let mut cols = 0;
        for line in s.split('\n') {
            let n = line.chars().count();
            rows += n.max(1).div_ceil(width);
            cols = cols.max(n.min(width));
        }
        (cols as f32 * unit,rows as f32 * if font.line_height>0. {font.line_height} else {font.size*1.4})
    }
}
