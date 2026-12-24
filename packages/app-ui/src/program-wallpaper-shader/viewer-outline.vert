
#include <common>
#include <skinning_pars_vertex>
uniform float Qnhj;uniform float Qfn0;uniform vec2 Q0f4;uniform sampler2D Qvwp;
#ifdef Qqwx
attribute vec4 tangent;attribute vec4 Qswu;
#endif
varying vec2 vUv;varying vec3 Q67v;
#ifdef Q3wj
varying vec3 Qpyr;
#endif
void main(){vUv=uv;vec3 objectNormal=normalize(normal);
#ifdef Qqwx
vec3 Qydf=normalize(tangent.xyz);vec3 Q59o=cross(objectNormal,Qydf)*tangent.w;vec2 Qnfn=Qswu.xy;float Qjpp=sqrt(1.0-min(dot(Qnfn,Qnfn),1.0));objectNormal=Qnfn.x*Qydf+Qnfn.y*Q59o+Qjpp*objectNormal;
#endif
#include <skinbase_vertex>
#include <skinnormal_vertex>
#include <begin_vertex>
#include <skinning_vertex>
Q67v=(modelMatrix*vec4(transformed,1.0)).xyz;
#ifdef Q3wj
Qpyr=normalize(mat3(modelMatrix)*objectNormal);
#endif
vec4 mvPosition=modelViewMatrix*vec4(transformed,1.0);gl_Position=projectionMatrix*mvPosition;vec3 n=normalize(normalMatrix*objectNormal);vec2 Q92j=(projectionMatrix*vec4(n,0.0)).xy;Q92j*=inversesqrt(max(dot(Q92j,Q92j),1e-12));Q92j.x*=Q0f4.y/Q0f4.x;float Q8vv=isOrthographic?1.0/projectionMatrix[1][1]:atan(1.0/projectionMatrix[1][1]);float w=gl_Position.w;vec2 Q68p=Q92j*(0.392699/Q8vv*Qnhj*clamp(w*Q8vv*4.583663,0.0,1.0)*0.005);vec2 Q4j8=min(max(w,0.0),1.570796/Q8vv)/Q0f4;Q68p=mix(Q68p,sign(Q68p)*Q4j8,vec2(lessThan(abs(Q68p),Q4j8)));float Qbsb=Qfn0;
#ifdef Qb53
vec2 Qy30=texture2D(Qvwp,uv).rg;Q68p*=Qy30.r;Qbsb*=Qy30.g;
#endif
gl_Position.xy+=Q68p;vec4 Qerz=projectionMatrix*vec4(mvPosition.xy,mvPosition.z-0.1*Qbsb,1.0);gl_Position.z=Qerz.z*w/Qerz.w;}
