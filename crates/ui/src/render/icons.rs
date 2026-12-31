//! Original 24-DIP vector paths. Their tiny, closed set of absolute SVG
//! commands is parsed once per drawing device, never from a user's document.
use super::v;
use std::collections::HashMap;
use windows::{
    Win32::Graphics::Direct2D::{Common::*, *},
    core::Result,
};
use windows_numerics::Vector2;

pub(super) struct Icons {
    factory: ID2D1Factory,
    data: HashMap<String, String>,
    geometries: HashMap<String, ID2D1PathGeometry>,
}
impl Icons {
    pub fn new(factory: ID2D1Factory) -> Self {
        Self {
            factory,
            data: serde_json::from_str(include_str!("../../../../assets/icons/paths.json"))
                .expect("bundled vector paths"),
            geometries: HashMap::new(),
        }
    }
    pub fn get(&mut self, key: &str) -> Option<&ID2D1PathGeometry> {
        if !self.geometries.contains_key(key) {
            let g = icon(&self.factory, self.data.get(key)?).ok()?;
            self.geometries.insert(key.to_string(), g);
        }
        self.geometries.get(key)
    }
}

#[derive(Default)]
struct Reader<'a>(&'a str);
impl Reader<'_> {
    fn number(&mut self) -> f32 {
        self.0 = self.0.trim_start_matches([' ', ',']);
        let end = self
            .0
            .char_indices()
            .find(|(i, c)| *i > 0 && !c.is_ascii_digit() && *c != '.')
            .map_or(self.0.len(), |(i, _)| i);
        let (n, tail) = self.0.split_at(end);
        self.0 = tail;
        n.parse().expect("vector number")
    }
    fn point(&mut self) -> Vector2 {
        v(self.number(), self.number())
    }
}

fn icon(factory: &ID2D1Factory, data: &str) -> Result<ID2D1PathGeometry> {
    let path = unsafe { factory.CreatePathGeometry()? };
    let sink = unsafe { path.Open()? };
    let mut cur = v(0., 0.);
    let mut ctrl = cur;
    let mut input = Reader(data);
    let mut cmd = ' ';
    let mut open = false;
    unsafe {
        sink.SetFillMode(D2D1_FILL_MODE_ALTERNATE);
        loop {
            input.0 = input.0.trim_start_matches([' ', ',']);
            let Some(ch) = input.0.chars().next() else {
                break;
            };
            if ch.is_ascii_alphabetic() {
                cmd = ch;
                input.0 = &input.0[1..];
            }
            match cmd {
                'F' => {
                    let _ = input.number();
                }
                'M' => {
                    if open {
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    }
                    cur = input.point();
                    sink.BeginFigure(cur, D2D1_FIGURE_BEGIN_FILLED);
                    open = true;
                    cmd = 'L';
                }
                'H' => {
                    cur.X = input.number();
                    sink.AddLine(cur);
                }
                'V' => {
                    cur.Y = input.number();
                    sink.AddLine(cur);
                }
                'L' => {
                    cur = input.point();
                    sink.AddLine(cur);
                }
                'Q' => {
                    let point1 = input.point();
                    cur = input.point();
                    sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                        point1,
                        point2: cur,
                    });
                }
                'S' | 'C' => {
                    let point1 = if cmd == 'S' {
                        v(2. * cur.X - ctrl.X, 2. * cur.Y - ctrl.Y)
                    } else {
                        input.point()
                    };
                    ctrl = input.point();
                    cur = input.point();
                    sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                        point1,
                        point2: ctrl,
                        point3: cur,
                    });
                }
                'A' => {
                    let size = D2D_SIZE_F {
                        width: input.number(),
                        height: input.number(),
                    };
                    let angle = input.number();
                    let large = input.number() != 0.;
                    let clockwise = input.number() != 0.;
                    cur = input.point();
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: cur,
                        size,
                        rotationAngle: angle,
                        sweepDirection: if clockwise {
                            D2D1_SWEEP_DIRECTION_CLOCKWISE
                        } else {
                            D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
                        },
                        arcSize: if large {
                            D2D1_ARC_SIZE_LARGE
                        } else {
                            D2D1_ARC_SIZE_SMALL
                        },
                    });
                }
                'Z' => {
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    open = false;
                    cmd = ' ';
                }
                _ => panic!("Unsupported command in packaged UI path: {cmd}"),
            }
            if !matches!(cmd, 'C' | 'S') {
                ctrl = cur;
            }
        }
        if open {
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        }
        sink.Close()?;
    }
    Ok(path)
}

#[test]
fn every_packaged_icon_creates_working_geometry() {
    let f: ID2D1Factory =
        unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }.unwrap();
    let mut icons = Icons::new(f);
    let names: Vec<_> = icons.data.keys().cloned().collect();
    assert_eq!(names.len(), 45);
    for key in names {
        let g = icons
            .get(&key)
            .unwrap_or_else(|| panic!("invalid icon {key}"));
        let bounds = unsafe { g.GetBounds(None) }.unwrap();
        assert!(
            (bounds.right - bounds.left) > 1. && (bounds.bottom - bounds.top) > 1.,
            "{key}"
        );
    }
}
