uniform sampler2D hair_albedo : source_color, filter_linear_mipmap_anisotropic, repeat_enable;
uniform vec4 tint : source_color = vec4(1.0);
uniform float alpha_cut : hint_range(0.0, 1.0) = 0.5;
uniform float root_dark : hint_range(0.0, 1.0) = 0.45;
uniform float root_length : hint_range(0.01, 1.0) = 0.35;
uniform float roughness : hint_range(0.05, 1.0) = 0.4;
uniform float shift = 0.05;
uniform float specular : hint_range(0.0, 4.0) = 1.0;
uniform float scatter : hint_range(0.0, 4.0) = 0.35;
uniform float scatter_floor : hint_range(0.0, 1.0) = 0.25;
uniform float shadow_bias : hint_range(0.0, 0.9) = 0.1;
uniform bool use_baked_shadow = true;
uniform int debug_view = 0;
instance uniform vec3 hair_sway = vec3(0.0);
uniform float sway_max_angle : hint_range(0.0, 1.2) = 0.5;
instance uniform vec2 near_dissolve = vec2(0.0);

varying vec4 sh_a;
varying vec4 sh_b;
varying float sh_c;
varying float has_sh;
varying mat3 bind_from_view;
varying vec3 strand_vertex;
varying vec3 strand_view;
varying vec3 hair_colour;
varying float card_weight;

vec3 hair_rotate_min(vec3 from_n, vec3 to_n, vec3 x) {
	vec3 v = cross(from_n, to_n);
	float c = dot(from_n, to_n);
	if (c < -0.999) {
		return -x;
	}
	return x * c + cross(v, x) + v * (dot(v, x) / (1.0 + c));
}

vec3 hair_sway_offset(float strand_w) {
	float r = max(strand_w - 1.0, 0.0);
	vec3 off = hair_sway * (r * r);
	float lim = tan(sway_max_angle) * r;
	float l = length(off);
	return l > lim ? off * (lim / max(l, 1e-9)) : off;
}

float hair_dissolve_hash(vec2 c) {
	uvec2 q = uvec2(ivec2(c)) * uvec2(1597334673u, 3812015801u);
	uint n = (q.x ^ q.y) * 1597334673u;
	return float(n) * (1.0 / 4294967296.0);
}

bool hair_near_dissolved(vec3 view_position, vec2 frag_coord) {
	if (near_dissolve.y <= 0.0) {
		return false;
	}
	float keep = smoothstep(near_dissolve.x, near_dissolve.y, length(view_position));
	return keep < 1.0 && keep <= hair_dissolve_hash(frag_coord);
}

struct HairVertex {
	float has;
	mat3 bind_from_view;
	vec3 strand;
};

HairVertex hair_vertex(vec4 c2, vec4 c3, vec3 n_model, vec3 b_model, mat4 modelview) {
	HairVertex o;
	vec3 n0 = c2.yzw;
	o.has = (use_baked_shadow && dot(n0, n0) > 0.25) ? 1.0 : 0.0;
	mat3 view_to_model = inverse(mat3(modelview));
	o.strand = mat3(modelview) * b_model;
	o.bind_from_view = view_to_model;
	if (o.has < 0.5) {
		return o;
	}
	n0 = normalize(n0);
	vec3 n = normalize(n_model);
	vec3 s0 = c3.xyz;
	if (c3.w < 0.5) {
		vec3 any_axis = abs(n0.y) < 0.9 ? vec3(0.0, 1.0, 0.0) : vec3(1.0, 0.0, 0.0);
		s0 = normalize(cross(n0, any_axis));
	}
	vec3 s = hair_rotate_min(n0, n, s0);
	s = normalize(s - n * dot(n, s));
	o.strand = mat3(modelview) * s;
	mat3 bind_frame = mat3(s0, n0, cross(s0, n0));
	mat3 model_frame = mat3(s, n, cross(s, n));
	o.bind_from_view = bind_frame * transpose(model_frame) * view_to_model;
	return o;
}

vec4 hair_surface(vec2 uv) {
	vec4 c = texture(hair_albedo, uv) * tint;
	c.rgb *= mix(1.0 - root_dark, 1.0, smoothstep(0.0, root_length, uv.y));
	return c;
}

float hair_card_weight(vec3 p, vec2 uv) {
	float uv_rate = length(dFdx(uv)) + length(dFdy(uv));
	float p_rate = length(dFdx(p)) + length(dFdy(p));
	return smoothstep(0.4, 1.5, uv_rate / max(p_rate, 1e-9));
}

vec3 hair_strand(vec3 along, vec3 n) {
	vec3 b = along - n * dot(n, along);
	float l = length(b);
	if (l > 1e-4) {
		return b / l;
	}
	vec3 any_axis = abs(n.x) < 0.9 ? vec3(1.0, 0.0, 0.0) : vec3(0.0, 1.0, 0.0);
	return normalize(cross(n, any_axis));
}

float hair_mean_transmittance() {
	return has_sh > 0.5 ? clamp(sh_a.x * 0.282095, 0.0, 1.0) : 1.0;
}

float hair_transmittance(vec3 light_view) {
	if (has_sh < 0.5) {
		return 1.0;
	}
	vec3 d = normalize(bind_from_view * light_view);
	float y = 0.282095 * sh_a.x + 0.488603 * (sh_a.y * d.y + sh_a.z * d.z + sh_a.w * d.x);
	y += 1.092548 * (sh_b.x * d.x * d.y + sh_b.y * d.y * d.z + sh_b.w * d.x * d.z);
	y += 0.315392 * sh_b.z * (3.0 * d.z * d.z - 1.0) + 0.546274 * sh_c * (d.x * d.x - d.y * d.y);
	return clamp((y - shadow_bias) / (1.0 - shadow_bias), 0.0, 1.0);
}

vec3 hair_fake_normal(vec3 u, vec3 v) {
	vec3 n = v - u * dot(u, v);
	float l = length(n);
	return l > 1e-5 ? n / l : v;
}

float hair_gauss(float b, float x) {
	return exp(-0.5 * x * x / (b * b)) / (b * 2.5066283);
}

float hair_fresnel(float c) {
	float x = 1.0 - clamp(c, 0.0, 1.0);
	float x2 = x * x;
	return 0.04652 + 0.95348 * x2 * x2 * x;
}

vec3 hair_light(vec3 c, vec3 u, vec3 v, vec3 l, float att) {
	float sin_i = clamp(dot(l, u), -1.0, 1.0);
	float sin_r = clamp(dot(v, u), -1.0, 1.0);
	float cos_i = sqrt(1.0 - sin_i * sin_i);
	float cos_r = sqrt(1.0 - sin_r * sin_r);
	float cos_d = sqrt(clamp(0.5 + 0.5 * (cos_i * cos_r + sin_i * sin_r), 1e-4, 1.0));
	vec3 lp = l - u * sin_i;
	vec3 vp = v - u * sin_r;
	float cos_phi = dot(lp, vp) * inversesqrt(max(dot(lp, lp) * dot(vp, vp), 1e-8));
	float cos_half_phi = sqrt(clamp(0.5 + 0.5 * cos_phi, 0.0, 1.0));
	float b2 = roughness * roughness;
	float sum_s = sin_i + sin_r;
	float m_r = hair_gauss(b2, sum_s + 2.0 * shift);
	float m_tt = hair_gauss(0.5 * b2, sum_s - shift);
	float m_trt = hair_gauss(2.0 * b2, sum_s - 4.0 * shift);
	vec3 r = vec3(m_r * 0.25 * cos_half_phi * hair_fresnel(sqrt(clamp(0.5 + 0.5 * dot(l, v), 0.0, 1.0))) * specular);
	float a = 1.0 / (1.19 / cos_d + 0.36 * cos_d);
	float h_tt = (1.0 + a * (0.6 - 0.8 * cos_phi)) * cos_half_phi;
	float h2 = min(h_tt * h_tt, 1.0);
	vec3 cc = max(c, vec3(1e-4));
	float f_tt = hair_fresnel(cos_d * sqrt(1.0 - h2));
	vec3 tt = m_tt * (1.0 - f_tt) * (1.0 - f_tt) * pow(cc, vec3(sqrt(max(1.0 - h2 * a * a, 0.0)) / (2.0 * cos_d))) * exp(-3.65 * cos_phi - 3.98);
	float f_trt = hair_fresnel(cos_d * 0.5);
	vec3 trt = m_trt * (1.0 - f_trt) * (1.0 - f_trt) * f_trt * pow(cc, vec3(0.8 / cos_d)) * exp(17.0 * cos_phi - 16.78);
	vec3 n = hair_fake_normal(u, v);
	float luma = max(dot(cc, vec3(0.2126, 0.7152, 0.0722)), 1e-4);
	vec3 sc = sqrt(cc) * ((dot(n, l) + 1.0) / (4.0 * PI)) * pow(cc / luma, vec3(1.0 - att)) * scatter;
	return (r + tt + trt) * att * card_weight + sc * mix(scatter_floor, 1.0, att);
}
