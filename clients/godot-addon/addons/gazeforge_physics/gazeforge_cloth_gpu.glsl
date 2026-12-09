#[compute]
#version 450

layout(local_size_x = 256, local_size_y = 1, local_size_z = 1) in;

struct DInfo {
	float pinp;
	float freep;
	float tie_len;
	int tie;
	int n_links;
	int n_pc;
	float inv_sm;
	int coll;
	int pad0;
	int pad1;
	int pad2;
	int pad3;
};

struct Link {
	int q;
	float rest;
	float coef;
	float pad;
};

struct Member {
	vec3 rel;
	int c;
};

struct Range {
	int begin;
	int end;
	float inv_n;
	int pad;
};

struct SkinV {
	vec4 p;
	vec4 n;
	ivec4 j0;
	ivec4 j1;
	vec4 w0;
	vec4 w1;
};

layout(set = 0, binding = 0, std430) restrict readonly buffer Params {
	uint nd;
	uint nh;
	uint n_clusters;
	uint n_pieces;
	uint n_coll;
	uint substeps;
	uint iters;
	uint sm_every;
	uint polar_iters;
	uint n_pants;
	uint k_cand;
	uint flags;
	uint n_bones;
	uint np;
	uint pad_u0;
	uint pad_u1;
	float dt;
	float damp;
	float omega;
	float sm;
	float margin;
	float reach;
	float h;
	float pad_f;
	vec4 accel;
} P;

layout(set = 0, binding = 1, std430) restrict buffer XdB { vec4 Xd[]; };
layout(set = 0, binding = 2, std430) restrict buffer XpdB { vec4 Xpd[]; };
layout(set = 0, binding = 3, std430) restrict readonly buffer GidB { int gidl[]; };
layout(set = 0, binding = 4, std430) restrict buffer SlB { vec4 Sl[]; };
layout(set = 0, binding = 5, std430) restrict readonly buffer DInfoB { DInfo dinfo[]; };
layout(set = 0, binding = 6, std430) restrict readonly buffer LinkB { Link links[]; };
layout(set = 0, binding = 7, std430) restrict readonly buffer ClusterB { Range clusters[]; };
layout(set = 0, binding = 8, std430) restrict readonly buffer CMemB { int c_mem[]; };
layout(set = 0, binding = 9, std430) restrict readonly buffer CRelB { vec4 c_rel[]; };
layout(set = 0, binding = 10, std430) restrict buffer QuatB { vec4 quat[]; };
layout(set = 0, binding = 11, std430) restrict buffer CRB { vec4 CR[]; };
layout(set = 0, binding = 12, std430) restrict readonly buffer PcB { Member pc[]; };
layout(set = 0, binding = 13, std430) restrict readonly buffer PieceB { Range pieces[]; };
layout(set = 0, binding = 14, std430) restrict readonly buffer RLocB { int r_loc[]; };
layout(set = 0, binding = 15, std430) restrict readonly buffer RRelB { vec4 r_rel[]; };
layout(set = 0, binding = 16, std430) restrict readonly buffer CandB { int cand[]; };
layout(set = 0, binding = 17, std430) restrict buffer PSB { vec4 pS[]; };
layout(set = 0, binding = 18, std430) restrict buffer PNB { vec4 pN[]; };
layout(set = 0, binding = 19, std430) restrict readonly buffer JSkinB { SkinV jskin[]; };
layout(set = 0, binding = 20, std430) restrict readonly buffer PSkinB { SkinV pskin[]; };
layout(set = 0, binding = 21, std430) restrict readonly buffer BoneB { mat4 bones[]; };
layout(set = 0, binding = 22, std430) restrict buffer StatB { uint stats[]; };
layout(set = 0, binding = 23, std430) restrict buffer OutB { vec4 OUT[]; };

const uint T = 256u;
const uint MAX_CAND = 16u;
const int MAX_LOCAL = 1536;

shared vec4 sl4[MAX_LOCAL];

#define SYNC memoryBarrierShared(); barrier()
#define SYNC_BUF memoryBarrierShared(); memoryBarrierBuffer(); barrier()

vec3 lget(int i) {
	return sl4[i].xyz;
}

void lset(int i, vec3 v) {
	sl4[i] = vec4(v, 0.0);
}

mat3 q_mat(vec4 q) {
	float w = q.x, x = q.y, y = q.z, z = q.w;
	return mat3(
			vec3(1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + w * z), 2.0 * (x * z - w * y)),
			vec3(2.0 * (x * y - w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + w * x)),
			vec3(2.0 * (x * z + w * y), 2.0 * (y * z - w * x), 1.0 - 2.0 * (x * x + y * y)));
}

vec4 q_mul(vec4 a, vec4 b) {
	return vec4(a.x * b.x - a.y * b.y - a.z * b.z - a.w * b.w,
			a.x * b.y + a.y * b.x + a.z * b.w - a.w * b.z,
			a.x * b.z - a.y * b.w + a.z * b.x + a.w * b.y,
			a.x * b.w + a.y * b.z - a.z * b.y + a.w * b.x);
}

vec4 polar(mat3 A, vec4 q) {
	for (uint i = 0u; i < P.polar_iters; i++) {
		mat3 R = q_mat(q);
		vec3 num = cross(R[0], A[0]) + cross(R[1], A[1]) + cross(R[2], A[2]);
		float den = abs(dot(R[0], A[0]) + dot(R[1], A[1]) + dot(R[2], A[2])) + 1e-9;
		vec3 om = num / den;
		float w = length(om);
		if (w < 1e-9) {
			break;
		}
		q = q_mul(vec4(cos(0.5 * w), (om / w) * sin(0.5 * w)), q);
		q /= length(q);
	}
	return q;
}

vec3 skin_point(SkinV v) {
	vec4 p = vec4(v.p.xyz, 1.0);
	vec3 s = vec3(0.0);
	for (int k = 0; k < 4; k++) {
		if (v.w0[k] != 0.0) {
			s += v.w0[k] * (bones[v.j0[k]] * p).xyz;
		}
		if (v.w1[k] != 0.0) {
			s += v.w1[k] * (bones[v.j1[k]] * p).xyz;
		}
	}
	return s;
}

vec3 skin_normal(SkinV v) {
	vec3 s = vec3(0.0);
	for (int k = 0; k < 4; k++) {
		if (v.w0[k] != 0.0) {
			s += v.w0[k] * (mat3(bones[v.j0[k]]) * v.n.xyz);
		}
		if (v.w1[k] != 0.0) {
			s += v.w1[k] * (mat3(bones[v.j1[k]]) * v.n.xyz);
		}
	}
	return s / max(length(s), 1e-12);
}

void main() {
	uint tid = gl_LocalInvocationID.x;
	int nd = int(P.nd);
	int nl = nd + int(P.nh);
	if ((P.flags & 1u) != 0u) {
		for (uint p = tid; p < P.np; p += T) {
			OUT[p] = vec4(skin_point(jskin[p]), 0.0);
		}
	}
	if ((P.flags & 2u) != 0u) {
		for (uint v = tid; v < P.n_pants; v += T) {
			pS[v] = vec4(skin_point(pskin[v]), 0.0);
			pN[v] = vec4(skin_normal(pskin[v]), 0.0);
		}
	}
	if (tid == 0u) {
		stats[0] = 0u;
	}
	SYNC_BUF;
	for (int i = int(tid); i < nl; i += int(T)) {
		if ((P.flags & 1u) != 0u) {
			Sl[i] = OUT[gidl[i]];
		}
		lset(i, i < nd ? Xd[i].xyz : Sl[i].xyz);
	}
	SYNC;
	vec3 g_dt2 = P.accel.xyz * (P.dt * P.dt);
	int me = int(tid);
	bool mine = me < nd;
	DInfo dme;
	if (mine) {
		dme = dinfo[me];
	} else {
		dme.n_links = 0;
		dme.coll = -1;
	}
	for (uint sub = 0u; sub < P.substeps; sub++) {
		for (int i = int(tid); i < nd; i += int(T)) {
			vec3 x = lget(i);
			vec3 v = (x - Xpd[i].xyz) * P.damp;
			Xpd[i] = vec4(x, 0.0);
			DInfo di = dinfo[i];
			if (di.freep > 0.0) {
				x += v + g_dt2;
			}
			x += di.pinp * (Sl[i].xyz - x);
			lset(i, x);
		}
		SYNC;
		vec3 csp = vec3(0.0);
		vec3 csn = vec3(0.0);
		bool cnear = false;
		if (dme.coll >= 0) {
			vec3 x = lget(me);
			uint row = uint(dme.coll) * P.k_cand;
			uint kc = min(P.k_cand, MAX_CAND);
			float d2[MAX_CAND];
			float dmin = 1e30;
			for (uint q = 0u; q < kc; q++) {
				vec3 dv = x - pS[cand[row + q]].xyz;
				d2[q] = dot(dv, dv);
				dmin = min(dmin, d2[q]);
			}
			float inv_h2 = 1.0 / (P.h * P.h);
			float ws = 0.0;
			for (uint q = 0u; q < kc; q++) {
				int c = cand[row + q];
				float w = exp(-(d2[q] - dmin) * inv_h2);
				ws += w;
				csp += w * pS[c].xyz;
				csn += w * pN[c].xyz;
			}
			csp /= ws;
			csn /= max(length(csn), 1e-12);
			cnear = sqrt(dmin) < P.reach;
		}
		for (uint it = 0u; it < P.iters; it++) {
			vec3 xnew = vec3(0.0);
			if (mine) {
				int i = me;
				int nlk = dme.n_links;
				vec3 x = lget(i);
				vec3 corr = vec3(0.0);
				int j = 0;
				for (; j + 3 < nlk; j += 4) {
					Link l0 = links[j * nd + i];
					Link l1 = links[(j + 1) * nd + i];
					Link l2 = links[(j + 2) * nd + i];
					Link l3 = links[(j + 3) * nd + i];
					vec3 d0 = lget(l0.q) - x;
					vec3 d1 = lget(l1.q) - x;
					vec3 d2 = lget(l2.q) - x;
					vec3 d3 = lget(l3.q) - x;
					float n0 = length(d0);
					float n1 = length(d1);
					float n2 = length(d2);
					float n3 = length(d3);
					corr += (l0.coef * (n0 - l0.rest) / max(n0, 1e-12)) * d0;
					corr += (l1.coef * (n1 - l1.rest) / max(n1, 1e-12)) * d1;
					corr += (l2.coef * (n2 - l2.rest) / max(n2, 1e-12)) * d2;
					corr += (l3.coef * (n3 - l3.rest) / max(n3, 1e-12)) * d3;
				}
				for (; j < nlk; j++) {
					Link lk = links[j * nd + i];
					vec3 d = lget(lk.q) - x;
					float n = length(d);
					corr += (lk.coef * (n - lk.rest) / max(n, 1e-12)) * d;
				}
				xnew = x + corr;
			}
			SYNC;
			if (mine) {
				lset(me, xnew);
			}
			if (P.sm > 0.0 && (it % P.sm_every) == P.sm_every - 1u) {
				SYNC;
				for (uint c = tid; c < P.n_clusters; c += T) {
					Range r = clusters[c];
					vec3 cen = vec3(0.0);
					for (int m = r.begin; m < r.end; m++) {
						cen += lget(c_mem[m]);
					}
					cen *= r.inv_n;
					mat3 A = mat3(0.0);
					for (int m = r.begin; m < r.end; m++) {
						vec3 rel = lget(c_mem[m]) - cen;
						vec3 r0 = c_rel[m].xyz;
						A[0] += rel * r0.x;
						A[1] += rel * r0.y;
						A[2] += rel * r0.z;
					}
					vec4 q = polar(A, quat[c]);
					quat[c] = q;
					mat3 R = q_mat(q);
					CR[3u * c] = vec4(R[0], cen.x);
					CR[3u * c + 1u] = vec4(R[1], cen.y);
					CR[3u * c + 2u] = vec4(R[2], cen.z);
				}
				SYNC_BUF;
				if (mine && dme.freep > 0.0 && dme.n_pc > 0) {
					vec3 acc = vec3(0.0);
					for (int j = 0; j < dme.n_pc; j++) {
						Member mb = pc[j * nd + me];
						vec4 c0 = CR[3 * mb.c];
						vec4 c1 = CR[3 * mb.c + 1];
						vec4 c2 = CR[3 * mb.c + 2];
						acc += mat3(c0.xyz, c1.xyz, c2.xyz) * mb.rel + vec3(c0.w, c1.w, c2.w);
					}
					vec3 x = lget(me);
					lset(me, x + P.sm * dme.freep * (acc * dme.inv_sm - x));
				}
			}
			for (int i = int(tid); i < nd; i += int(T)) {
				float pp = i == me ? dme.pinp : dinfo[i].pinp;
				if (pp > 0.0) {
					vec3 x = lget(i);
					lset(i, x + pp * (Sl[i].xyz - x));
				}
			}
			if (P.n_pieces > 0u) {
				SYNC;
				for (uint pk = tid; pk < P.n_pieces; pk += T) {
					Range r = pieces[pk];
					vec3 cen = vec3(0.0);
					for (int m = r.begin; m < r.end; m++) {
						cen += lget(r_loc[m]);
					}
					cen *= r.inv_n;
					mat3 A = mat3(0.0);
					for (int m = r.begin; m < r.end; m++) {
						vec3 rel = lget(r_loc[m]) - cen;
						vec3 r0 = r_rel[m].xyz;
						A[0] += rel * r0.x;
						A[1] += rel * r0.y;
						A[2] += rel * r0.z;
					}
					vec4 q = polar(A, quat[P.n_clusters + pk]);
					quat[P.n_clusters + pk] = q;
					mat3 R = q_mat(q);
					for (int m = r.begin; m < r.end; m++) {
						lset(r_loc[m], R * r_rel[m].xyz + cen);
					}
				}
				SYNC;
			}
			uint hits = 0u;
			if (mine && (dme.tie >= 0 || dme.coll >= 0)) {
				vec3 x = lget(me);
				if (dme.tie >= 0) {
					vec3 a = lget(dme.tie);
					vec3 d = x - a;
					float n = length(d);
					if (n > dme.tie_len) {
						x = a + d / n * dme.tie_len;
					}
				}
				if (dme.coll >= 0) {
					float sd = dot(x - csp, csn);
					float mg = (P.flags & 4u) != 0u ? intBitsToFloat(dme.pad0) : P.margin;
					if (sd < mg && cnear) {
						x += (mg - sd) * csn;
						hits++;
					}
				}
				lset(me, x);
			}
			if (it == P.iters - 1u && sub == P.substeps - 1u) {
				atomicAdd(stats[0], hits);
			}
			SYNC;
		}
	}
	for (int i = int(tid); i < nd; i += int(T)) {
		vec3 x = lget(i);
		Xd[i] = vec4(x, 0.0);
		OUT[gidl[i]] = vec4(x, 0.0);
	}
}
