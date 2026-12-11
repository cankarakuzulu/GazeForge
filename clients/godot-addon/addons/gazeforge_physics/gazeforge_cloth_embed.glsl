#[compute]
#version 450

layout(local_size_x = 64, local_size_y = 1, local_size_z = 1) in;

struct Embed {
	ivec4 k;
	vec4 w;
	vec4 rel[4];
	vec4 nrel[4];
};

layout(set = 0, binding = 0, std430) restrict readonly buffer EParams {
	uint nv;
	uint tex_w;
	uint pad0;
	uint pad1;
} E;

layout(set = 0, binding = 1, std430) restrict readonly buffer ProxyB { vec4 X[]; };
layout(set = 0, binding = 2, std430) restrict readonly buffer QuatB { vec4 quat[]; };
layout(set = 0, binding = 3, std430) restrict readonly buffer EmbedB { Embed emb[]; };
layout(set = 0, binding = 4, std430) restrict readonly buffer ClusB { int clus_of[]; };
layout(set = 0, binding = 5, rgba32f) uniform restrict writeonly image2D pos_out;
layout(set = 0, binding = 6, rgba32f) uniform restrict writeonly image2D nrm_out;

mat3 q_mat(vec4 q) {
	float w = q.x;
	float x = q.y;
	float y = q.z;
	float z = q.w;
	return mat3(
		vec3(1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + w * z), 2.0 * (x * z - w * y)),
		vec3(2.0 * (x * y - w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + w * x)),
		vec3(2.0 * (x * z + w * y), 2.0 * (y * z - w * x), 1.0 - 2.0 * (x * x + y * y)));
}

void main() {
	uint v = gl_GlobalInvocationID.x;
	if (v >= E.nv) {
		return;
	}
	ivec2 t = ivec2(int(v % E.tex_w), int(v / E.tex_w));
	Embed e = emb[v];
	float ws = e.w.x + e.w.y + e.w.z + e.w.w;
	if (ws <= 0.0) {
		imageStore(pos_out, t, vec4(0.0));
		imageStore(nrm_out, t, vec4(0.0));
		return;
	}
	vec3 p = vec3(0.0);
	vec3 n = vec3(0.0);
	for (int j = 0; j < 4; j++) {
		int k = e.k[j];
		int c = clus_of[k];
		mat3 R = c >= 0 ? q_mat(quat[c]) : mat3(1.0);
		p += e.w[j] * (R * e.rel[j].xyz + X[k].xyz);
		n += e.w[j] * (R * e.nrel[j].xyz);
	}
	imageStore(pos_out, t, vec4(p, 1.0));
	imageStore(nrm_out, t, vec4(n / max(length(n), 1e-12), 1.0));
}
