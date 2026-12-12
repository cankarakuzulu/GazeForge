use std::collections::BTreeMap;

use crate::capture::{EAR_NOSE_PITCH_DEG, HAND_POINTS, Take3, finger_profiles, pitched, rest_body};
use crate::clip_retarget::detect;
use crate::rig::{Node, Pose, Rig, globals, mat_q, qmul, qnorm};

type V3 = [f64; 3];
type Q = [f64; 4];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Channel {
    Pos(usize),
    Rot(usize),
}

#[derive(Debug)]
pub struct Bvh {
    pub names: Vec<String>,
    pub parents: Vec<Option<usize>>,
    pub offsets: Vec<V3>,
    channels: Vec<Vec<Channel>>,
    pub frame_time: f64,
    pub frames: Vec<Vec<f64>>,
}

pub fn parse(text: &str) -> Result<Bvh, String> {
    let mut tokens = text.split_whitespace().peekable();
    let mut next = |what: &str| tokens.next().ok_or(format!("bvh: the file ends before {what}"));
    let mut names: Vec<String> = Vec::new();
    let mut parents = Vec::new();
    let mut offsets = Vec::new();
    let mut channels = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    let mut end_site = 0usize;
    let mut pending: Option<usize> = None;
    let number = |t: &str, what: &str| t.parse::<f64>().map_err(|_| format!("bvh: {what} is not a number ({t})"));
    if next("HIERARCHY")? != "HIERARCHY" {
        return Err("bvh: the file does not start with HIERARCHY".into());
    }
    loop {
        let t = next("MOTION")?;
        match t {
            "ROOT" | "JOINT" | "End" => {
                let name = if t == "End" {
                    next("End Site")?;
                    end_site += 1;
                    let parent = stack.last().map(|&p| names[p].clone()).unwrap_or_default();
                    format!("{parent}_end{end_site}")
                } else {
                    next("a joint name")?.to_string()
                };
                if t == "ROOT" && !stack.is_empty() {
                    return Err("bvh: a second ROOT inside the hierarchy".into());
                }
                names.push(name);
                parents.push(stack.last().copied());
                offsets.push([0.0; 3]);
                channels.push(Vec::new());
                pending = Some(names.len() - 1);
            }
            "{" => stack.push(pending.take().ok_or("bvh: a { without a joint")?),
            "}" => {
                stack.pop().ok_or("bvh: a } without a joint")?;
            }
            "OFFSET" => {
                let j = *stack.last().ok_or("bvh: OFFSET outside a joint")?;
                for c in 0..3 {
                    offsets[j][c] = number(next("an OFFSET value")?, "OFFSET")?;
                }
            }
            "CHANNELS" => {
                let j = *stack.last().ok_or("bvh: CHANNELS outside a joint")?;
                let n = number(next("the channel count")?, "the channel count")? as usize;
                for _ in 0..n {
                    let c = next("a channel name")?;
                    let axis = match c.chars().next().map(|x| x.to_ascii_uppercase()) {
                        Some('X') => 0,
                        Some('Y') => 1,
                        Some('Z') => 2,
                        _ => return Err(format!("bvh: unknown channel {c}")),
                    };
                    channels[j].push(if c.to_ascii_lowercase().ends_with("position") {
                        Channel::Pos(axis)
                    } else if c.to_ascii_lowercase().ends_with("rotation") {
                        Channel::Rot(axis)
                    } else {
                        return Err(format!("bvh: unknown channel {c}"));
                    });
                }
            }
            "MOTION" => break,
            "Site" => {}
            other => return Err(format!("bvh: unexpected word {other} in the hierarchy")),
        }
    }
    if names.is_empty() || !stack.is_empty() {
        return Err("bvh: the hierarchy has no joint or its braces do not close".into());
    }
    if next("Frames:")? != "Frames:" {
        return Err("bvh: MOTION is not followed by Frames:".into());
    }
    let count = number(next("the frame count")?, "the frame count")? as usize;
    let (a, b) = (next("Frame Time:")?, next("Frame Time:")?);
    if a != "Frame" || b != "Time:" {
        return Err("bvh: no Frame Time:".into());
    }
    let frame_time = number(next("the frame time")?, "the frame time")?;
    if frame_time <= 0.0 {
        return Err("bvh: the frame time is not above 0".into());
    }
    let width: usize = channels.iter().map(Vec::len).sum();
    let mut frames = Vec::with_capacity(count);
    for f in 0..count {
        let mut row = Vec::with_capacity(width);
        for _ in 0..width {
            row.push(number(next(&format!("frame {f}"))?, &format!("a value of frame {f}"))?);
        }
        frames.push(row);
    }
    Ok(Bvh { names, parents, offsets, channels, frame_time, frames })
}

fn axis_q(axis: usize, deg: f64) -> Q {
    let h = deg.to_radians() / 2.0;
    let mut q = [0.0, 0.0, 0.0, h.cos()];
    q[axis] = h.sin();
    q
}

impl Bvh {
    fn rig(&self, rename: &dyn Fn(&str) -> String) -> Rig {
        let nodes: Vec<Node> = (0..self.names.len())
            .map(|i| Node { name: rename(&self.names[i]), parent: self.parents[i], matrix: None, q: [0.0, 0.0, 0.0, 1.0], t: self.offsets[i], s: [1.0; 3] })
            .collect();
        let names = crate::rig::unique_names(&nodes);
        Rig { joints: (0..nodes.len()).collect(), nodes, names }
    }

    fn pose(&self, frame: &[f64]) -> Pose {
        let mut pose = Pose::new();
        let mut at = 0usize;
        for (j, chans) in self.channels.iter().enumerate() {
            let mut t = self.offsets[j];
            let mut q = [0.0, 0.0, 0.0, 1.0];
            for c in chans {
                let v = frame[at];
                at += 1;
                match *c {
                    Channel::Pos(a) => t[a] = v,
                    Channel::Rot(a) => q = qmul(q, axis_q(a, v)),
                }
            }
            pose.insert(j, crate::rig::Override { q: Some(qnorm(q)), t: Some(t) });
        }
        pose
    }
}

const STRIP: &str = "mixamorig:";

pub struct Imported {
    pub take: Take3,
    pub preset: &'static str,
    pub joints: usize,
    pub frames: usize,
    pub missing: Vec<&'static str>,
}

pub fn to_take(b: &Bvh, up_z: bool) -> Result<Imported, String> {
    let tries: [&dyn Fn(&str) -> String; 3] = [
        &|n: &str| n.to_string(),
        &|n: &str| n.strip_prefix(STRIP).unwrap_or(n).to_string(),
        &|n: &str| format!("{STRIP}{}", n.strip_prefix(STRIP).unwrap_or(n)),
    ];
    let (rig, preset, profile) = tries
        .iter()
        .find_map(|rename| {
            let rig = b.rig(*rename);
            let (preset, map) = detect(&rig)?;
            let profile: BTreeMap<&'static str, usize> = map.iter().filter_map(|(p, n)| rig.names.get(n).map(|&i| (*p, i))).collect();
            Some((rig, preset, profile))
        })
        .ok_or("bvh: no humanoid map fits the joint names (tried them as they are, without and with the mixamorig: prefix)")?;
    let fix = |p: V3| if up_z { [p[0], p[2], -p[1]] } else { p };
    let rest = globals(&rig.nodes, &Pose::new());
    let rest_pos: Vec<V3> = rest.iter().map(|m| fix([m[3], m[7], m[11]])).collect();
    let body = rest_body(&rest_pos, &profile)?;
    let nose_dir = pitched(&body, EAR_NOSE_PITCH_DEG);
    let points: [(&str, &'static str); 14] = [
        ("hip_l", "LeftUpperLeg"), ("hip_r", "RightUpperLeg"), ("knee_l", "LeftLowerLeg"), ("knee_r", "RightLowerLeg"),
        ("ankle_l", "LeftFoot"), ("ankle_r", "RightFoot"), ("toe_l", "LeftToes"), ("toe_r", "RightToes"),
        ("shoulder_l", "LeftUpperArm"), ("shoulder_r", "RightUpperArm"), ("elbow_l", "LeftLowerArm"), ("elbow_r", "RightLowerArm"),
        ("wrist_l", "LeftHand"), ("wrist_r", "RightHand"),
    ];
    let missing: Vec<&'static str> = points.iter().filter(|(_, p)| !profile.contains_key(p)).map(|(_, p)| *p).collect();
    let head = profile.get("Head").copied();
    let size = {
        let d = |a: V3, c: V3| ((a[0] - c[0]).powi(2) + (a[1] - c[1]).powi(2) + (a[2] - c[2]).powi(2)).sqrt();
        d(rest_pos[profile["LeftUpperLeg"]], rest_pos[profile["RightUpperLeg"]])
    };
    let mut names: Vec<String> = points.iter().map(|(n, _)| n.to_string()).collect();
    names.extend(["ear_l", "ear_r", "nose"].map(String::from));
    let mut fingers: Vec<([&str; 4], [usize; 3], V3)> = Vec::new();
    for (k, side) in ["Left", "Right"].iter().enumerate() {
        for f in 0..5 {
            let bones = finger_profiles(side, f).map(|p| profile.get(p.as_str()).copied());
            if let [Some(a), Some(b), Some(c)] = bones {
                let past = std::array::from_fn(|i| rest[c][i * 4 + 3] - rest[b][i * 4 + 3]);
                fingers.push((HAND_POINTS[k][f], [a, b, c], past));
            }
        }
    }
    names.extend(fingers.iter().flat_map(|(p, _, _)| p.map(String::from)));
    let mut frames = Vec::with_capacity(b.frames.len());
    for (f, row) in b.frames.iter().enumerate() {
        let g = globals(&rig.nodes, &b.pose(row));
        let pos = |i: usize| fix([g[i][3], g[i][7], g[i][11]]);
        let mut pts: Vec<Option<V3>> = points.iter().map(|(_, p)| profile.get(p).map(|&i| pos(i))).collect();
        match head {
            Some(h) => {
                let qh = mat_q(&g[h]);
                let fix_q = [-(0.5f64).sqrt(), 0.0, 0.0, (0.5f64).sqrt()];
                let q = if up_z { qmul(qmul(fix_q, qh), [-fix_q[0], 0.0, 0.0, fix_q[3]]) } else { qh };
                let rot = |v: V3| {
                    let p = qmul(qmul(q, [v[0], v[1], v[2], 0.0]), [-q[0], -q[1], -q[2], q[3]]);
                    [p[0], p[1], p[2]]
                };
                let c = pos(h);
                let side = rot(body.left.map(|x| x * 0.5 * size));
                let nose = rot(nose_dir.map(|x| x * size));
                pts.push(Some([c[0] + side[0], c[1] + side[1], c[2] + side[2]]));
                pts.push(Some([c[0] - side[0], c[1] - side[1], c[2] - side[2]]));
                pts.push(Some([c[0] + nose[0], c[1] + nose[1], c[2] + nose[2]]));
            }
            None => pts.extend([None, None, None]),
        }
        for (_, [a, b, c], past) in &fingers {
            pts.extend([*a, *b, *c].map(|i| Some(pos(i))));
            let m = &g[*c];
            pts.push(Some(fix(std::array::from_fn(|r| m[r * 4] * past[0] + m[r * 4 + 1] * past[1] + m[r * 4 + 2] * past[2] + m[r * 4 + 3]))));
        }
        frames.push((f as u64, pts));
    }
    let fps = 1.0 / b.frame_time;
    let fps = if (fps - fps.round()).abs() < 0.01 { fps.round() } else { fps };
    let take = Take3 { fps, names, frames };
    Ok(Imported { take, preset, joints: b.names.len(), frames: b.frames.len(), missing })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMALL: &str = "HIERARCHY
ROOT Hips
{
  OFFSET 0 50 0
  CHANNELS 6 Xposition Yposition Zposition Zrotation Xrotation Yrotation
  JOINT Chest
  {
    OFFSET 0 10 0
    CHANNELS 3 Zrotation Xrotation Yrotation
    End Site
    {
      OFFSET 0 5 0
    }
  }
}
MOTION
Frames: 3
Frame Time: 0.033333
0 90 0 0 0 0 0 0 0
1 90 2 90 0 0 0 30 0
0 0 0 90 90 0 0 0 0
";

    #[test]
    fn channels_apply_in_file_order_and_a_position_channel_replaces_the_offset() {
        let b = parse(SMALL).unwrap();
        assert_eq!(b.names, vec!["Hips", "Chest", "Chest_end1"]);
        assert_eq!(b.parents, vec![None, Some(0), Some(1)]);
        assert!((1.0 / b.frame_time - 30.0).abs() < 1e-3);
        let rig = b.rig(&|n| n.to_string());
        let g = globals(&rig.nodes, &b.pose(&b.frames[1]));
        let p = |i: usize| [g[i][3], g[i][7], g[i][11]];
        let close = |a: V3, e: V3| (0..3).all(|k| (a[k] - e[k]).abs() < 1e-9);
        assert!(close(p(0), [1.0, 90.0, 2.0]), "a position channel replaces the offset: {:?}", p(0));
        assert!(close(p(1), [-9.0, 90.0, 2.0]), "the hips turn 90 degrees about Z: {:?}", p(1));
        let tip = [-9.0 - 5.0 * (30f64).to_radians().cos(), 90.0, 2.0 + 5.0 * (30f64).to_radians().sin()];
        assert!(close(p(2), tip), "the chest's X turn, then the hips' Z turn: {:?} against {tip:?}", p(2));
        let g = globals(&rig.nodes, &b.pose(&b.frames[2]));
        let chest = [g[1][3], g[1][7], g[1][11]];
        assert!(close(chest, [0.0, 0.0, 10.0]), "Z then X in the file: X turns the offset first: {chest:?}");
    }

    fn humanoid(prefix: &str) -> String {
        let joints: [(&str, Option<usize>, [f64; 3]); 17] = [
            ("Hips", None, [0.0, 90.0, 0.0]), ("Spine", Some(0), [0.0, 10.0, 0.0]), ("Neck", Some(1), [0.0, 40.0, 0.0]), ("Head", Some(2), [0.0, 10.0, 0.0]),
            ("LeftShoulder", Some(1), [5.0, 35.0, 0.0]), ("LeftArm", Some(4), [12.0, 0.0, 0.0]), ("LeftForeArm", Some(5), [28.0, 0.0, 0.0]), ("LeftHand", Some(6), [25.0, 0.0, 0.0]),
            ("RightShoulder", Some(1), [-5.0, 35.0, 0.0]), ("RightArm", Some(8), [-12.0, 0.0, 0.0]), ("RightForeArm", Some(9), [-28.0, 0.0, 0.0]), ("RightHand", Some(10), [-25.0, 0.0, 0.0]),
            ("LeftUpLeg", Some(0), [9.0, 0.0, 0.0]), ("LeftLeg", Some(12), [0.0, -42.0, 0.0]), ("LeftFoot", Some(13), [0.0, -42.0, 0.0]),
            ("RightUpLeg", Some(0), [-9.0, 0.0, 0.0]), ("RightLeg", Some(15), [0.0, -42.0, 0.0]),
        ];
        let mut all = joints.to_vec();
        all.push(("RightFoot", Some(16), [0.0, -42.0, 0.0]));
        let mut text = String::from("HIERARCHY
");
        fn open(all: &[(&str, Option<usize>, [f64; 3])], j: usize, prefix: &str, text: &mut String) {
            let (n, p, o) = all[j];
            text.push_str(&format!("{} {prefix}{n}
{{
OFFSET {} {} {}
CHANNELS {}
", if p.is_none() { "ROOT" } else { "JOINT" }, o[0], o[1], o[2],
                                   if p.is_none() { "6 Xposition Yposition Zposition Zrotation Xrotation Yrotation" } else { "3 Zrotation Xrotation Yrotation" }));
            for (k, c) in all.iter().enumerate() {
                if c.1 == Some(j) {
                    open(all, k, prefix, text);
                }
            }
            text.push_str("}
");
        }
        open(&all, 0, prefix, &mut text);
        let width = 6 + 3 * (all.len() - 1);
        let mut rest = vec!["0".to_string(); width];
        rest[1] = "90".into();
        let rest = rest.join(" ");
        let mut moved = vec!["0".to_string(); width];
        moved[1] = "80".into();
        text.push_str(&format!("MOTION
Frames: 2
Frame Time: 0.033333
{rest}
{}
", moved.join(" ")));
        text
    }

    #[test]
    fn a_mixamo_skeleton_without_its_prefix_becomes_a_take_with_joint_positions() {
        for prefix in ["", "mixamorig:"] {
            let i = to_take(&parse(&humanoid(prefix)).unwrap(), false).unwrap();
            assert_eq!(i.preset, "mixamo", "prefix {prefix:?}");
            assert_eq!(i.take.fps, 30.0);
            assert_eq!(i.missing, vec!["LeftToes", "RightToes"]);
            let at = |f: usize, n: &str| i.take.frames[f].1[i.take.names.iter().position(|x| x == n).unwrap()];
            assert_eq!(at(0, "knee_l"), Some([9.0, 48.0, 0.0]));
            assert_eq!(at(1, "knee_l"), Some([9.0, 38.0, 0.0]));
            assert_eq!(at(0, "wrist_r"), Some([-70.0, 135.0, 0.0]));
            assert_eq!(at(0, "toe_l"), None);
            let (ear, nose) = (at(0, "ear_l").unwrap(), at(0, "nose").unwrap());
            assert!(ear[0] > 0.0 && (ear[1] - 150.0).abs() < 1e-9 && nose[2] > 0.0, "ear {ear:?} nose {nose:?}");
        }
    }

    #[test]
    fn a_broken_file_is_refused_with_a_reason() {
        assert!(parse("HIERARCHY ROOT Hips { OFFSET 0 0 }").unwrap_err().contains("bvh"));
        assert!(parse(&SMALL.replace("Frames: 3", "Frames: 4")).unwrap_err().contains("frame 3"));
        assert!(parse(&SMALL.replace("Zrotation Xrotation Yrotation\n    End", "Wrotation Xrotation Yrotation\n    End")).unwrap_err().contains("unknown channel"));
    }
}
