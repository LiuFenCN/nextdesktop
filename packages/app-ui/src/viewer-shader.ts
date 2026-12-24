/**
 * 查看器自定义 shader GLSL 参考（源自 fan 站解密片段 A[25]/[26]+[32]+[27]）。
 *
 * ⚠️ 这是 GLSL 参考，不是可直接 `new THREE.ShaderMaterial` 的成品：
 * 查看器真实载体是在 GLTFLoader 生成的标准 MeshStandardMaterial 上用
 * `onBeforeCompile` 注入这些函数并替换标准 chunk（见 docs/program-wallpaper-shader/README.md §7）。
 * 裸 ShaderMaterial 会跳过骨骼蒙皮，角色变形错误，阶段 B 落地时必须走补丁路线。
 */
import * as THREE from "three";

/** 主顶点 shader（A[25]）。 */
export const VIEWER_VERTEX_SHADER = `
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
`;

/** 主片元 shader（A[26] + A[32] + A[27]）。 */
export const VIEWER_FRAGMENT_SHADER = `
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


uniform float Qtsk;float Q9k3(vec3 N,float a){if(Qtsk==0.0)return a;vec3 Qz35=dFdx(N);vec3 Qzb2=dFdy(N);float variance=0.15*(dot(Qz35,Qz35)+dot(Qzb2,Qzb2));float Qge1=min(2.0*variance,0.2);return sqrt(min(a*a+Qge1,1.0));}


vec3 Q7b4(vec3 N,vec3 Quh1,vec3 V,float Q7ao,vec3 Qdpm){vec3 Qt8q=normalize(Quh1+V);float Qq2p=max(dot(N,Quh1),0.0);float Qpzu=max(dot(N,Qt8q),0.0);float Qjax=max(dot(N,V),0.0);float Qrv2=max(dot(V,Qt8q),0.0);float a2=Q7ao*Q7ao*Q7ao*Q7ao;float d=(Qpzu*a2-Qpzu)*Qpzu+1.0;float D=a2/(d*d);float Qijb=0.5/(Qq2p*sqrt(Qjax*Qjax*(1.0-a2)+a2)+Qjax*sqrt(Qq2p*Qq2p*(1.0-a2)+a2)+1e-4);float Qknm=pow(1.0-Qrv2,5.0);vec3 F=Qdpm*(1.0-Qknm)+Qknm;return min(F*D*Qijb,vec3(2048.0));}vec2 Qb87(float Qjax,float Q7ao){float r2=Q7ao*Q7ao;float Q74t=r2*r2*r2;float v2=Qjax*Qjax;float v3=v2*Qjax;float a=(0.036546+3.32707*Qjax+(9.0632-9.04756*Qjax)*r2)/(1.0+3.59685*v2-1.36772*v3+(9.04401-16.3174*v2+9.22949*v3)*r2+(5.56589+19.7886*v2-20.2123*v3)*Q74t);float b=(0.99044-1.28514*Qjax+(1.29678-0.755907*Qjax)*r2)/(1.0+2.92338*Qjax+59.4188*v3+(20.3225-27.0302*Qjax+222.592*v3)*r2+(121.563+626.13*Qjax+316.627*v3)*Q74t);return vec2(a,b);}vec3 Q0ud(float Qjax,float Qq2p,float Q7ao,vec3 Qdpm){float x=1.0-Q7ao;float Qf2z=min(0.409255+x*(1.04997+x*(-0.076195-0.383026*x)),0.999);vec2 Q6la=Qb87(Qjax,Q7ao);vec2 Qzni=Qb87(Qq2p,Q7ao);float Qnox=(1.0-Q6la.x-Q6la.y)*(1.0-Qzni.x-Qzni.y);vec3 Qte8=Qdpm+(1.0-Qdpm)/21.0;return Qnox*Qf2z/(1.0-Qf2z)*Qte8*Qte8/(1.0-Qte8*(1.0-Qf2z));}vec3 Qz34(vec3 pos,out vec3 Quh1){vec3 Qx9s=Quxb-pos;float dist=length(Qx9s);Quh1=Qx9s/max(dist,1e-4);float r=dist/Q8qs;float Qfpe=pow(1.0-min(r*r,1.0),Q1zj);float Qvps=clamp((dot(-Quh1,Q3fh)-Qeh9.x)*Qeh9.y,0.0,1.0);return Qlfx*Qfpe*Qvps*Qvps;}vec3 Qzvk(vec3 N){vec4 n=vec4(N,1.0);return max(vec3(dot(Qw2t,n),dot(Q0kx,n),dot(Qzzs,n)),0.0)*Qx00;}float Qxzd(vec3 Qx7t,vec3 N){float Qbrb=dot(Qx7t,vec3(0.212673,0.715152,0.072175));float Qmo4=max(dot(Qb6l.xyz,N)+Qb6l.w,1e-4);float Q75k=(2.0*min(abs(Qbrb/Qmo4),1.0)+Qbrb)/(Qmo4+2.0);return mix(1.0,Q75k,Qlfo);}
#ifdef Qmm9
vec3 Ql9s(vec3 Qqmw,float Q7ao){float c=cos(Qb75);float s=sin(Qb75);vec3 dir=vec3(c*Qqmw.x-s*Qqmw.z,Qqmw.y,s*Qqmw.x+c*Qqmw.z);return textureCubeUV(Qcf0,dir,Q7ao).rgb;}
#endif
void main(){vec4 diffuseColor=texture2D(Qsqi,vUv)*vec4(Qebj,Qbg4);
#if defined(Qcn3) && defined(ALPHA_TO_COVERAGE)
float Q6ii=smoothstep(Qtw7,Qtw7+fwidth(diffuseColor.a),diffuseColor.a);if(Q6ii==0.0)discard;
#elif defined(Qcn3)
if(diffuseColor.a<Qtw7)discard;
#endif
#include <clipping_planes_fragment>
vec3 Qkl5=diffuseColor.rgb;vec3 N=normalize(Qpyr);
#ifdef Qb5f
vec2 Qduc=texture2D(Q53d,vUv).xy*2.0-1.0;
#ifdef Q5po
Qduc*=step(vec2(0.012),abs(Qduc));float Qa2n=max(sqrt(max(1.0-dot(Qduc,Qduc),0.0)),0.000488);
#else
float Qa2n=sqrt(1.0-min(dot(Qduc,Qduc),1.0));
#endif
Qduc*=Q93o;
#ifdef Qeza
vec3 T=Qrog.xyz;vec3 B=(Qrog.w>0.0?1.0: -1.0)*cross(Qpyr,T);N=normalize(T*Qduc.x+B*Qduc.y+Qpyr*Qa2n);
#else
N=normalize(Qcby(Q67v,N,vUv)*vec3(Qduc.x,-Qduc.y,Qa2n));
#endif
#endif
#ifdef DOUBLE_SIDED
if(!gl_FrontFacing)N= -N;
#endif
float Qqg4=Q00e;float Q7ao=Q5qd;float Qi9j=1.0;
#ifdef Qoyv
vec3 Q7cc=texture2D(Qld7,vUv).rgb;Qi9j=1.0+Q8pn*(Q7cc.r-1.0);Q7ao*=Q7cc.g;Qqg4*=Q7cc.b;
#endif
vec3 Qrel=vec3(0.0);
#ifdef Q6z3
vec3 Q4lp=texture2D(Qtrs,vUv).rgb;Qrel=Q4lp.r*Q6ud+Qzbs*(Q4lp.g*Qs7g+Q4lp.b*Qju5);Qrel*=mix(Qkl5,vec3(1.0),Quzw);
#endif
#ifdef DOUBLE_SIDED
if(!gl_FrontFacing)Qrel=Qymh;
#endif
vec3 V=normalize(cameraPosition-Q67v);float Qjax=max(dot(N,V),0.0);vec3 diffuse=Qkl5*(1.0-Qqg4);vec3 Qdpm=mix(vec3(0.04),Qkl5,Qqg4);float Qic8=max(dot(N,Qj5w),0.0);float Qvlu=sqrt(Q9k3(N,Q7ao*Q7ao));vec3 Qpoy=Q7b4(N,Qj5w,V,Qvlu,Qdpm)+Q0ud(Qjax,Qic8,Q7ao,Qdpm);vec3 color=Qcd9*Qic8*(diffuse+clamp(Qpoy,0.0,1000.0));vec3 Qqme;vec3 Qdkp=Qz34(Q67v,Qqme);float Qs9j=max(dot(N,Qqme),0.0);color+=Qdkp*Qs9j*(diffuse+Q7b4(N,Qqme,V,Qvlu,Qdpm));vec3 Qx7t=Qzvk(N);color+=diffuse*Qx7t*Qi9j;
#ifdef Qmm9
vec2 Qiga=Qb87(Qjax,Q7ao);float e=Qiga.x+Qiga.y;vec3 Q2tp=(Qdpm*Qiga.x+Qiga.y)*(1.0+Qdpm*(1.0-e)/e);color+=Ql9s(reflect(-V,N),Q7ao)*Qewf*Q2tp*Qi9j*Qxzd(Qx7t,N);
#endif
color+=Qrel;
#ifdef Q0d5
gl_FragColor=vec4(color,diffuseColor.a);
#elif defined(Qcn3) && defined(ALPHA_TO_COVERAGE)
gl_FragColor=vec4(color,Q6ii);
#else
gl_FragColor=vec4(color,1.0);
#endif
#include <tonemapping_fragment>
#include <colorspace_fragment>
}
`;

/**
 * 查看器光照阵列默认值（取自 fan 站 Kr / N / Lt 常量，离线反推）。
 * 阶段 B 接 ShaderMaterial 时按这些值填 uniform；未接的次级光/环境 cone 保持保守。
 */
export const VIEWER_LIGHT_DEFAULTS = {
  mainLightDir: new THREE.Vector3(0.35, 0.7, 1).normalize(),
  mainLightColor: new THREE.Color(1, 1, 1).multiplyScalar(0.9),
  ambient: 0.725,
  skinShadowTint: new THREE.Color(0.878, 0.93, 1.122),
  rimTint: new THREE.Color(1.187, 0.927, 0.813),
} as const;

export interface ViewerMaterialInputs {
  /** GLTFLoader 生成的标准材质，作为贴图/颜色/透明度来源。 */
  source: THREE.MeshStandardMaterial;
  /** 主光方向（归一化）。 */
  keyLightDir: THREE.Vector3;
  /** 主光颜色（已乘强度）。 */
  keyLightColor: THREE.Color;
  /** 环境强度（对应查看器 Qx00）。 */
  ambient: number;
  /** 环境贴图（PMREM / cubeUV）。 */
  envMap: THREE.Texture | null;
  /** 环境反射强度。 */
  envIntensity: number;
}

/**
 * 复刻查看器 `ll`/`al`/`rl`：用解密 GLSL 构建主表面 ShaderMaterial。
 * 次级光、环境 cone、轮廓光暂用保守默认；光照由现有场景灯喂入对应 uniform。
 */
export function buildViewerMaterial({
  source,
  keyLightDir,
  keyLightColor,
  ambient,
  envMap,
  envIntensity,
}: ViewerMaterialInputs): THREE.ShaderMaterial {
  const defines: Record<string, string> = {};
  if (source.normalMap) defines.Qb5f = "";
  if (source.emissiveMap) defines.Q6z3 = "";
  if (source.transparent) defines.Q0d5 = "";
  if (source.alphaTest > 0) defines.Qcn3 = "";
  if (envMap) defines.Qmm9 = "";

  const uniforms: Record<string, THREE.IUniform> = {
    Qsqi: { value: source.map ?? null },
    Qebj: { value: source.color.clone() },
    Qbg4: { value: source.opacity },
    Qtw7: { value: source.alphaTest },
    Q53d: { value: source.normalMap },
    Q93o: { value: 1 },
    Qld7: { value: source.roughnessMap },
    Q5qd: { value: source.roughness },
    Q00e: { value: source.metalness },
    Q8pn: { value: source.aoMap ? source.aoMapIntensity : 0 },
    Qtrs: { value: source.emissiveMap },
    Q6ud: { value: source.emissive.clone() },
    Qs7g: { value: new THREE.Color(0, 0, 0) },
    Qju5: { value: new THREE.Color(0, 0, 0) },
    Qzbs: { value: 0 },
    Quzw: { value: 1 },
    Qymh: { value: new THREE.Color(1, 1, 1) },
    // 主光
    Qj5w: { value: keyLightDir.clone() },
    Qcd9: { value: keyLightColor.clone() },
    // 次级点光：关闭
    Quxb: { value: new THREE.Vector3(0, 0, 0) },
    Q3fh: { value: new THREE.Vector3(1, 0, 0) },
    Qlfx: { value: new THREE.Color(0, 0, 0) },
    Q8qs: { value: 1 },
    Q1zj: { value: 1 },
    Qeh9: { value: new THREE.Vector2(1, 1) },
    // 环境 cone（保守：单向上 cone）
    Qw2t: { value: new THREE.Vector4(0, 1, 0, 1) },
    Q0kx: { value: new THREE.Vector4(0, 0, 0, 0) },
    Qzzs: { value: new THREE.Vector4(0, 0, 0, 0) },
    Qx00: { value: ambient },
    // 环境反射
    Qcf0: { value: envMap },
    Qewf: { value: envMap ? envIntensity : 0 },
    Qb75: { value: 0 },
    // 轮廓光：关闭
    Qb6l: { value: new THREE.Vector4(0, 0, 0, 0) },
    Qlfo: { value: 0 },
    Qtsk: { value: 1 },
  };

  return new THREE.ShaderMaterial({
    uniforms,
    defines,
    vertexShader: VIEWER_VERTEX_SHADER,
    fragmentShader: VIEWER_FRAGMENT_SHADER,
    side: source.side,
    transparent: source.transparent,
    blending: source.blending,
    depthWrite: source.depthWrite,
    depthTest: source.depthTest,
    clipping: true,
  });
}
