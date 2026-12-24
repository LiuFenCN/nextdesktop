
#include <common>
#include <clipping_planes_pars_fragment>
varying vec2 vUv;varying vec3 Qpyr;varying vec3 Q67v;
#ifdef Qeza
varying vec4 Qrog;
#endif
uniform sampler2D Qsqi;uniform vec3 Qebj;uniform float Qbg4;uniform float Qtw7;uniform sampler2D Q53d;uniform float Q93o;uniform sampler2D Qld7;uniform float Q5qd;uniform float Q00e;uniform float Q8pn;uniform sampler2D Qtrs;uniform vec3 Q6ud;uniform vec3 Qs7g;uniform vec3 Qju5;uniform float Qzbs;uniform float Quzw;uniform vec3 Qymh;uniform vec3 Qj5w;uniform vec3 Qcd9;uniform vec3 Quxb;uniform vec3 Q3fh;uniform vec3 Qlfx;uniform float Q8qs;uniform float Q1zj;uniform vec2 Qeh9;uniform vec4 Qw2t;uniform vec4 Q0kx;uniform vec4 Qzzs;uniform float Qx00;uniform sampler2D Qcf0;uniform float Qewf;uniform float Qb75;uniform vec4 Qb6l;uniform float Qlfo;
#ifdef Qmm9
#include <cube_uv_reflection_fragment>
#endif
#ifndef Qeza
mat3 Qcby(vec3 pos,vec3 N,vec2 uv){vec3 q0=dFdx(pos);vec3 q1=dFdy(pos);vec2 st0=dFdx(uv);vec2 st1=dFdy(uv);vec3 q1perp=cross(q1,N);vec3 q0perp=cross(N,q0);vec3 T=q1perp*st0.x+q0perp*st1.x;vec3 B=q1perp*st0.y+q0perp*st1.y;float det=max(dot(T,T),dot(B,B));float scale=det==0.0?0.0:inversesqrt(det);return mat3(T*scale,B*scale,N);}
#endif
