
#include <common>
#include <skinning_pars_vertex>
varying vec2 vUv;varying vec3 Qpyr;varying vec3 Q67v;
#ifdef Qnes
#ifndef USE_UV1
attribute vec2 uv1;
#endif
varying vec2 Qjbn;
#endif
#ifdef Qmcu
attribute vec4 tangent;varying vec4 Qrog;
#endif
void main(){vUv=uv;
#ifdef Qnes
Qjbn=uv1;
#endif
vec3 objectNormal=vec3(normal);
#include <skinbase_vertex>
#include <skinnormal_vertex>
#include <begin_vertex>
#include <skinning_vertex>
vec4 Qsfn=modelMatrix*vec4(transformed,1.0);Q67v=Qsfn.xyz;Qpyr=normalize(mat3(modelMatrix)*objectNormal);
#ifdef Qmcu
vec3 objectTangent=tangent.xyz;
#ifdef USE_SKINNING
objectTangent=(skinMatrix*vec4(objectTangent,0.0)).xyz;
#endif
vec3 Qa2a=normalize(mat3(modelMatrix)*objectTangent);Qa2a=Qa2a-Qpyr*dot(Qpyr,Qa2a);Qrog=vec4(Qa2a*inversesqrt(max(dot(Qa2a,Qa2a),1e-12)),tangent.w);
#endif
gl_Position=projectionMatrix*viewMatrix*Qsfn;}
