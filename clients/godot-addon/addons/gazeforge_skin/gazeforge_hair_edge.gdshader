shader_type spatial;
render_mode cull_disabled, blend_mix, depth_draw_never;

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
	if (c.a >= alpha_cut || c.a < 0.02 || debug_view != 0) {
		discard;
	}
	strand_view = hair_strand(strand_vertex, NORMAL);
	card_weight = hair_card_weight(VERTEX, UV) * c.a / alpha_cut;
	hair_colour = c.rgb;
	ALBEDO = c.rgb;
	NORMAL = hair_fake_normal(strand_view, VIEW);
	ROUGHNESS = 0.65;
	SPECULAR = 0.5;
	AO = hair_mean_transmittance();
	AO_LIGHT_AFFECT = 0.0;
	ALPHA = c.a;
}

void light() {
	SPECULAR_LIGHT += hair_light(hair_colour, strand_view, VIEW, LIGHT, ATTENUATION * hair_transmittance(LIGHT)) * LIGHT_COLOR;
}
