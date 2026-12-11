shader_type spatial;
render_mode cull_disabled, depth_draw_opaque;

#include "res://addons/gazeforge_skin/gazeforge_hair.gdshaderinc"

void vertex() {
	VERTEX += hair_sway_offset(CUSTOM3.w);
	HairVertex o = hair_vertex(CUSTOM2, CUSTOM3, NORMAL, BINORMAL, MODELVIEW_MATRIX);
	sh_a = CUSTOM0;
	sh_b = CUSTOM1;
	sh_c = CUSTOM2.x;
	has_sh = o.has;
	bind_from_view = o.bind_from_view;
	strand_vertex = o.strand;
}

void fragment() {
	if (hair_near_dissolved(VERTEX, FRAGCOORD.xy)) {
		discard;
	}
	vec4 c = hair_surface(UV);
	strand_view = hair_strand(strand_vertex, NORMAL);
	card_weight = hair_card_weight(VERTEX, UV);
	hair_colour = c.rgb;
	ALBEDO = c.rgb;
	NORMAL = hair_fake_normal(strand_view, VIEW);
	ROUGHNESS = 0.65;
	SPECULAR = 0.5;
	AO = hair_mean_transmittance();
	AO_LIGHT_AFFECT = 0.0;
	ALPHA = c.a;
	ALPHA_SCISSOR_THRESHOLD = alpha_cut;
	ALPHA_ANTIALIASING_EDGE = alpha_cut;
	ALPHA_TEXTURE_COORDINATE = UV * vec2(textureSize(hair_albedo, 0));
	if (debug_view == 1) {
		ALBEDO = vec3(0.0);
		EMISSION = vec3(hair_mean_transmittance());
	} else if (debug_view == 2) {
		ALBEDO = vec3(0.0);
		EMISSION = strand_view * 0.5 + 0.5;
	}
}

void light() {
	if (debug_view == 0) {
		SPECULAR_LIGHT += hair_light(hair_colour, strand_view, VIEW, LIGHT, ATTENUATION * hair_transmittance(LIGHT)) * LIGHT_COLOR;
	}
}
