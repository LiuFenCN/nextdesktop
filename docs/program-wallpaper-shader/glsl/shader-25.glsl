
#include <common>
#include <skinning_pars_vertex>
#include <clipping_planes_pars_vertex>
varying vec2 vUv;varying vec3 Qpyr;varying vec3 Q67v;
#ifdef Qeza
attribute vec4 tangent;varying vec4 Qrog;
#endif
void main(){vUv=uv;vec3 objectNormal=vec3(normal);
#include <skinbase_vertex>
#include <skinnormal_vertex>
#include <begin_vertex>
#include <skinning_vertex>
vec4 Qsfn=modelMatrix*vec4(transformed,1.0);Q67v=Qsfn.xyz;Qpyr=normalize(mat3(modelMatrix)*objectNormal);
#ifdef Qeza
vec3 objectTangent=tangent.xyz;
#ifdef USE_SKINNING
objectTangent=(skinMatrix*vec4(objectTangent,0.0)).xyz;
#endif
Qrog=vec4(normalize(mat3(modelMatrix)*objectTangent),tangent.w);
#endif
vec4 mvPosition=viewMatrix*Qsfn;gl_Position=projectionMatrix*mvPosition;
#include <clipping_planes_vertex>
}
