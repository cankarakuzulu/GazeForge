pub use gf_geom::humanoid::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::body_rig::RigDef;
    use crate::rig_presets;

    fn side_sign(rig: &RigDef, bone: &str) -> f64 {
        rig.bones.iter().find(|b| b.name == bone).map(|b| b.default_head[0].signum()).unwrap_or(0.0)
    }

    #[test]
    fn every_full_preset_maps_the_required_bones_as_a_hierarchy_on_the_right_sides() {
        let (ue, _) = rig_presets::preset("game_engine").unwrap();
        let ue = RigDef::parse(&ue).unwrap();
        let left = side_sign(&ue, "hand_l");
        assert!(left != 0.0);
        for name in rig_presets::names() {
            let Some(map) = godot(name) else {
                assert_eq!(name, "openpose", "only the joint set has no humanoid map");
                continue;
            };
            let (rig, _) = rig_presets::preset(name).unwrap();
            let rig = RigDef::parse(&rig).unwrap();
            let parent = |b: &str| rig.bones.iter().find(|x| x.name == b).and_then(|x| x.parent.clone());
            let bone_of = |p: &str| map.iter().find(|r| r.0 == p).map(|r| r.1.clone());
            for req in REQUIRED {
                assert!(bone_of(req).is_some(), "{name}: {req} is not mapped");
            }
            let mut seen = std::collections::HashSet::new();
            for (profile, bone) in &map {
                assert!(PROFILE.iter().any(|p| p.0 == *profile), "{name}: {profile} is not a profile bone");
                assert!(rig.bones.iter().any(|b| &b.name == bone), "{name}: {profile} -> {bone}, not a bone of the rig");
                assert!(seen.insert(bone.clone()), "{name}: {bone} mapped twice");
                let mut up = PROFILE.iter().find(|p| p.0 == *profile).and_then(|p| p.1);
                while let Some(u) = up {
                    if let Some(anc) = bone_of(u) {
                        let mut b = parent(bone);
                        let mut found = false;
                        while let Some(x) = b {
                            if x == anc {
                                found = true;
                                break;
                            }
                            b = parent(&x);
                        }
                        assert!(found, "{name}: {profile} ({bone}) is not under {u} ({anc})");
                        break;
                    }
                    up = PROFILE.iter().find(|p| p.0 == u).and_then(|p| p.1);
                }
                if profile.starts_with("Left") || profile.starts_with("Right") {
                    let want = if profile.starts_with("Left") { left } else { -left };
                    assert_eq!(side_sign(&rig, bone), want, "{name}: {profile} ({bone}) is on the other side");
                }
            }
        }
    }

    #[test]
    fn unity_names_shift_the_thumb_and_drop_the_root() {
        let u = unity("game_engine").unwrap();
        assert!(u.iter().any(|(p, b)| p == "LeftThumbProximal" && b == "thumb_01_l"));
        assert!(u.iter().any(|(p, b)| p == "LeftThumbIntermediate" && b == "thumb_02_l"));
        assert!(u.iter().all(|(p, _)| p != "Root" && !p.contains("Metacarpal")));
        assert!(unity("openpose").is_none());
    }
}
