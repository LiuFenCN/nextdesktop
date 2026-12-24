
#include <common>
#include <skinning_pars_vertex>
varying vec2 vUv;
#ifdef Qubg
#ifndef USE_UV1
attribute vec2 uv1;
#endif
varying vec2 Qjbn;
#endif
void main(){vUv=uv;
#ifdef Qubg
Qjbn=uv1;
#endif
#include <skinbase_vertex>
#include <begin_vertex>
#include <skinning_vertex>
gl_Position=projectionMatrix*viewMatrix*modelMatrix*vec4(transformed,1.0);}
