use serde_json::{Value, json};

use super::cloth::{Cloth, Piece};
use super::figure::Figure;
use super::parts;
use crate::tasks::groom::{add, scale, sub};

#[derive(Clone, Copy, PartialEq)]
pub enum Route {
    Left,
    Right,
    Both,
    Belt,
}

pub struct Strap {
    pub route: Route,
    pub width: f64,
    pub hip: f64,
    pub ease: f64,
    pub spacing: f64,
}

const ADULT_TORSO_M: f64 = 0.5;
const SHOULDER_ALONG: f64 = 0.75;
const BELT_KEYS: usize = 16;
const CROSS_LAYER_M: f64 = 0.003;

type Point = [f64; 3];

fn hit(f: &Figure, origin: Point, dir: Point, what: &str) -> Result<Point, String> {
    f.first_hit_from_outside(origin, dir, 0.0, 2.0).ok_or_else(|| format!("no body surface {what}"))
}

fn shoulder_loop(f: &Figure, p: &Strap, left: bool, hip_z: f64, ease: f64) -> Result<(Piece, Value), String> {
    let side = if left { 1.0 } else { -1.0 };
    let (clav, arm) = if left { (f.joint("clavicle_l")?, f.joint("upperarm_l")?) } else { (f.joint("clavicle_r")?, f.joint("upperarm_r")?) };
    let pelvis = f.joint("pelvis")?;
    let on_shoulder = add(clav, scale(sub(arm, clav), SHOULDER_ALONG));
    let top = f.first_hit_on_body([on_shoulder[0], on_shoulder[1], on_shoulder[2] + 0.5], [0.0, 0.0, -1.0], 0.0, 2.0).ok_or("no body surface on top of the shoulder")?;
    let hip = hit(f, [-side * 0.8, pelvis[1], hip_z], [side, 0.0, 0.0], "at the side of the hip")?;
    let mid_z = 0.5 * (top[2] + hip[2]);
    let mid_x = 0.5 * (top[0] + hip[0]);
    let front = hit(f, [mid_x, pelvis[1] - 0.8, mid_z], [0.0, 1.0, 0.0], "on the chest")?;
    let back = hit(f, [mid_x, pelvis[1] + 0.8, mid_z], [0.0, -1.0, 0.0], "on the back")?;
    let name = if left { "left strap" } else { "right strap" };
    let piece = parts::strap(f, name, &[top, front, hip, back, top], true, parts::Band { width: (p.width, p.width), across: 3 }, ease, p.spacing);
    let keys = json!({"shoulder": top, "chest": front, "hip": hip, "back": back});
    Ok((piece, keys))
}

fn belt(f: &Figure, p: &Strap, z: f64) -> Result<(Piece, Value), String> {
    let pelvis = f.joint("pelvis")?;
    let mut keys = Vec::with_capacity(BELT_KEYS + 1);
    for i in 0..BELT_KEYS {
        let a = std::f64::consts::TAU * i as f64 / BELT_KEYS as f64;
        let dir = [a.sin(), -a.cos(), 0.0];
        keys.push(hit(f, [pelvis[0] + 0.8 * dir[0], pelvis[1] + 0.8 * dir[1], z], scale(dir, -1.0), "round the waist")?);
    }
    keys.push(keys[0]);
    let piece = parts::strap(f, "belt", &keys, true, parts::Band { width: (p.width, p.width), across: 3 }, p.ease, p.spacing);
    Ok((piece, json!({"height_m": z, "keys": BELT_KEYS})))
}

pub fn make(f: &Figure, p: &Strap) -> Result<(Cloth, Value), String> {
    let pelvis = f.joint("pelvis")?;
    let neck = f.joint("neck_01")?;
    let spine1 = f.joint("spine_01")?;
    let k = (neck[2] - pelvis[2]) / ADULT_TORSO_M;
    let mut pieces = Vec::new();
    let mut placed = Vec::new();
    match p.route {
        Route::Belt => {
            let z = pelvis[2] + 0.5 * (spine1[2] - pelvis[2]);
            let (piece, keys) = belt(f, p, z)?;
            pieces.push(piece);
            placed.push(keys);
        }
        _ => {
            let hip_z = spine1[2] - p.hip * (spine1[2] - pelvis[2]);
            let sides: &[(bool, f64)] = match p.route {
                Route::Left => &[(true, 0.0)],
                Route::Right => &[(false, 0.0)],
                _ => &[(true, 0.0), (false, CROSS_LAYER_M)],
            };
            for &(left, layer) in sides {
                let (piece, keys) = shoulder_loop(f, p, left, hip_z, p.ease + layer)?;
                pieces.push(piece);
                placed.push(keys);
            }
        }
    }
    for piece in &mut pieces {
        piece.face_out(f);
    }
    let route = match p.route {
        Route::Left => "left",
        Route::Right => "right",
        Route::Both => "both",
        Route::Belt => "belt",
    };
    let report = json!({"torso_scale_to_adult": (k * 1000.0).round() / 1000.0, "route": route, "width_m": p.width, "hip": p.hip, "placed": placed,
                        "placed_by": {"shoulder": "on the body straight below the point 75 % of the way from the clavicle to the upper arm, on the body's own surface (the head is not looked at: a head wider than the shoulder line would catch it)", "hip": "on the body at the far side, at spine_01 - hip x (spine_01 - pelvis)", "chest and back": "on the body half way between shoulder and hip", "belt": "16 points round the body half way between pelvis and spine_01"},
                        "method": "a closed band pulled taut over the body through its key points (over one shoulder, across the chest to the other hip, up the back to the shoulder; or round the waist), at the ease off the body, kept out of it; worn over clothes by its z_depth (the layering pushes it out over what it is worn on). With route both the second strap lies one layer above the first where they cross"});
    Ok((Cloth { pieces }, report))
}
