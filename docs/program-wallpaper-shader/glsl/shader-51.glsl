;float Qx14(vec3 Quh1){float f=dot(Quh1,Qwsf);float s=dot(Quh1,Q5cn);vec2 l=vec2(s,f)/max(length(vec2(s,f)),1e-4);float t=clamp(l.y+Qb83,-1.0,1.0);vec2 uv=s<0.0?vUv:vec2(1.0-vUv.x,vUv.y);vec4 m=texture2D(Qgmp,uv);Qk1t=m.a;float Q2py=0.5*(m.r+m.g);float e=clamp(0.5-0.5*t,0.001,0.999);float Q75k=smoothstep(max(2.0*e-1.0,0.0),min(2.0*e,1.0),Q2py);return 2.0*Q75k-1.0+max(t,0.0);}uniform vec4 Qhxe;uniform float Qt44;uniform float Q3od;uniform float Qeyn;
#ifdef Q0ap
uniform vec3 Qf1x;uniform vec4 Q35c;uniform vec2 Q1ae;
#endif
#ifdef Qyb9
uniform sampler2D Qvhg;uniform vec3 Qmf6;
#endif
#ifdef Qih1
uniform mat3 Qfpv;uniform vec3 Q6e7;uniform vec3 Qaax;uniform float Qa63;
#ifdef HAS_MATCAP
uniform sampler2D Qga0;uniform vec4 Q3dd;
#endif
#endif
#ifdef Qtfs
const float Qz54= 