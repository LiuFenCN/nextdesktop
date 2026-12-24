
#ifdef Qmke
uniform float Qof7;uniform sampler2D Qzlo;uniform vec4 Qd8k;uniform vec4 Qhhp;uniform vec4 Q4z1;uniform float Q6zi;uniform float Quky;uniform float Qkf2;
#ifdef Qd4o
uniform sampler2D Qpu3;uniform vec4 Qrps;uniform vec4 Q968;uniform float Qvvn;
#endif
vec3 Ql1f(vec3 objectNormal){vec3 Qa81=vec3(-Q4z1.x,Q4z1.yz);vec3 dir=Quky==1.0?Qa81:Quky==2.0?mat3(modelMatrix)*objectNormal:mat3(modelMatrix)*Qa81;vec2 uv=vUv*Qd8k.xy+Qd8k.zw+Qhhp.xy*Qof7;float s=textureLod(Qzlo,vec2(uv.x,1.0-uv.y),0.0).r*(1.0+Qkf2)-Qkf2;
#ifdef Qd4o
vec2 Qan4=vUv*Qrps.xy+Qrps.zw+Q968.xy*Qof7;s*=1.0-0.2*Qvvn*(1.0-textureLod(Qpu3,vec2(Qan4.x,1.0-Qan4.y),0.0).r);
#endif
return dir*Q6zi*s;}
#endif
void main(){vUv=vec2(uv.x,1.0-uv.y);
#ifdef Q942
Qcfa=vec2(uv1.x,1.0-uv1.y);
#endif
#if defined(USE_COLOR_ALPHA)
vColor=color;
#elif defined(USE_COLOR)
vColor=vec4(color,1.0);
#else
vColor=vec4(1.0);
#endif
vec3 objectNormal=vec3(normal);
#include <skinbase_vertex>
#include <skinnormal_vertex>
#include <begin_vertex>
#include <skinning_vertex>
vec4 Qsfn=modelMatrix*vec4(transformed,1.0);
#ifdef Qmew
vec3 Qsb4=cameraPosition-Qsfn.xyz;vec3 Qota=cross(Qsb4,Qhkv.xyz);float Qpvn=length(Qota);if(Qpvn>0.0)Qsfn.xyz-=Qota/Qpvn*(0.5-vUv.y)*Qhkv.w;Qsfn.xyz+=normalize(Qsb4)*(min(max(length(Qsb4)-1.0,0.0),Q5z3)+0.001);
#elif defined(Qcdb)
vec3 Qsb4=cameraPosition-Qsfn.xyz;float Qcbi=length(Qsb4);Qsfn.xyz+=Qsb4/Qcbi*(min(max(Qcbi-1.0,0.0),Q5z3)+0.001);
#elif defined(Qmke)
vec3 Q1i8=normalize(cameraPosition-Qsfn.xyz);Qsfn.xyz+=Ql1f(objectNormal)+Q1i8*(Q5z3+0.001);
#else
Qsfn.xyz+=normalize(cameraPosition-Qsfn.xyz)*(Q5z3+0.001);
#endif
Q67v=Qsfn.xyz;
#ifdef Q1zv
mat3 Qbow=mat3(modelMatrix);vec3 Qmam=vec3(dot(vec3(Qbow[0][0],Qbow[1][0],Qbow[2][0]),vec3(Qbow[0][0],Qbow[1][0],Qbow[2][0])),dot(vec3(Qbow[0][1],Qbow[1][1],Qbow[2][1]),vec3(Qbow[0][1],Qbow[1][1],Qbow[2][1])),dot(vec3(Qbow[0][2],Qbow[1][2],Qbow[2][2]),vec3(Qbow[0][2],Qbow[1][2],Qbow[2][2])));Qpyr=normalize(Qbow*(objectNormal/Qmam));
#else
Qpyr=normalize(mat3(modelMatrix)*objectNormal);
#endif
gl_Position=projectionMatrix*viewMatrix*Qsfn;
