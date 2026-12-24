use std::fmt::Write;
fn nums(out:&mut String,v:&[f32]) {
    for &x in v {assert!(x.is_finite());write!(out," {}",(x*100.).round() as i64).unwrap()}
}
fn rgba(out:&mut String,c:Color) {nums(out,&[c.r,c.g,c.b,c.a])}
fn compare(src:&str,p:&DiagramStyle)->String {
    let mut out=String::new();
    let parsed=try_parse_with(src,p.max_items).is_ok();
    let s=match try_scene(src,p,Some((Hover::Edges,p.text.alpha(0.9)))) {
        Err(e)=>return format!("{} {}",if parsed {"layout"}else{"parse"},e),
        Ok(s)=>s
    };
    nums(&mut out,&[s.full[0],s.full[1],s.scale,s.turned as u8 as f32]);
    rgba(&mut out,s.pill);
    rgba(&mut out,s.lit);
    if let Some(t)=s.title {
        let f=canvas::title_font(p);
        let m=canvas::measure(&t,f);
        write!(out,"\nt{t}").unwrap();
        nums(&mut out,&[m.size[0],m.size[1],f.size,f.weight,f.line_height,m.wrap as u8 as f32]);
    }
    for part in s.pieces {
        write!(out,"\nk{} {}",part.key,part.shape.0.len()).unwrap();
        nums(&mut out,&[part.at[0],part.at[1],part.size[0],part.size[1]]);
    }
    fn path(out:&mut String,op:Op,offset:[f32;2]) {
        let (pts,flags,w,c)=match op {
            Op::Fill(points,c)=>(points,0,0.,c),
            Op::Stroke{points,closed,width,cap,color}=>(points,1+2*closed as u8+4*cap as u8,width,color)
        };
        write!(out,"\np{flags}").unwrap();
        nums(out,&[w]);
        rgba(out,c);
        for [x,y] in pts { nums(out,&[x+offset[0],y+offset[1]]) }
    }
    for op in s.ops {path(&mut out,op,s.ops_offset)}
    for (l,(key,_)) in s.labels.into_iter().zip(s.label_keys) {
        let f=l.font;
        write!(out,"\nl{key} {} {}",l.text,l.align as u8 + 4*l.wrap as u8 + 8*l.code.whole as u8 + 32*f.italic as u8).unwrap();
        nums(&mut out,&[l.at[0],l.at[1],l.size[0],l.size[1],f.size,f.weight,f.line_height]);
        rgba(&mut out,l.color);
        for r in l.code.ranges {write!(out," {}:{}",r.start,r.end).unwrap();}
    }
    for h in s.hovers {
        write!(out,"\nh{}",h.key).unwrap();
        nums(&mut out,&h.rect);
        for i in h.labels {write!(out," {i}").unwrap()}
        for op in h.lit.0 {path(&mut out,op,[0.,0.])}
    }
    out
}
fn main() {
    let args:Vec<_>=std::env::args().collect();
    let src=std::fs::read_to_string(&args[1]).unwrap();
    let p=DiagramStyle::neutral(args.iter().any(|s|s=="dark"));
    if args.iter().any(|s|s=="time") {
        let parsed=try_parse_with(&src,p.max_items).unwrap();
        let hover=Some((Hover::Edges,p.text.alpha(0.9)));
        for full in [false,true] {
            let mut samples=vec![];
            for _ in 0..25 {
                let t=std::time::Instant::now();
                let s=if full {
                    try_scene(std::hint::black_box(&src),&p,hover)
                } else {
                    lay_out(std::hint::black_box(&parsed),&p,hover)
                }.unwrap();
                samples.push(t.elapsed().as_nanos());
                std::hint::black_box(s);
            }
            samples.sort();
            println!("{} {} {}",samples[12],samples[0],samples[24]);
        }
    } else {print!("{}",compare(&src,&p))}
}
