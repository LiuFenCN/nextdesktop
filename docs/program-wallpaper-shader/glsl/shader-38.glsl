
#if defined(Q8g4) && defined(Qczv)
uniform vec4 Q5kq;uniform vec4 Q7ek;uniform float Qzs4;uniform mat3 Qfpv;
#ifdef Qtvs
uniform sampler2D Q1dd;uniform vec4 Q50i;uniform vec4 Qdex;uniform vec2 Qwp6;
#endif
vec3 Qavm;vec4 Qt4d;float Q2y4;float Q0e2;vec3 Q8fx(vec3 Qt8q){float x=dot(Qavm,Qt8q);float s=max(sqrt(max(1.0-x*x,0.0)),1e-4);float u=clamp(Qt4d.g*exp2(200.0*log2(s)),0.0,1.0);float v=x>0.0?Q2y4*Q2y4:0.0;
#ifdef Q4f1
vec3 Q68d=texture2D(Qof2,clamp(vec2(u,1.0-v),0.002,0.998)).rgb;
#else
vec3 Q68d=vec3(1.0);
#endif
return Q68d*u*Q2y4;}
#endif
