
#include <common>
uniform float Qof7;varying vec2 vUv;varying vec3 Q67v;varying vec3 Qpyr;varying vec4 vColor;
#ifdef Q862
varying vec2 Qcfa;varying vec4 Qnqy;uniform float Qy3i;
#define Qbsi Qcfa
#define Q5oc (Qnqy * Qy3i)
#elif defined(Q942)
varying vec2 Qcfa;
#define Qbsi Qcfa
#define Q5oc vec4(0.0)
#else
#define Qbsi vec2(0.0)
#define Q5oc vec4(0.0)
#endif
vec2 Qvcj(vec4 Qqrn,vec4 Qwpo,vec4 Qqmw,vec4 Qate,vec2 Q3n6,vec2 Quak,float Qicx){vec2 uv=Qqrn.x*vUv+Qqrn.y*Qbsi+Qqrn.z*Q3n6+Qqrn.w*Quak+Qwpo.xy*Qof7+Qwpo.zw*Qicx-0.5;uv=vec2(uv.x*Qqmw.x+uv.y*Qqmw.z,uv.x*Qqmw.y+uv.y*Qqmw.w)+0.5;return uv*Qate.xy+Qate.zw;}vec2 Qvcj(vec4 Qqrn,vec4 Qwpo,vec4 Qqmw,vec4 Qate,vec2 Quak){return Qvcj(Qqrn,Qwpo,Qqmw,Qate,vec2(0.0),Quak,0.0);}
