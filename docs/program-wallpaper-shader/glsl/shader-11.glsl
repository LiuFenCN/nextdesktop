
#ifdef Q93b
uniform float Qnu4,Q8kc,Q5iw,Qf5d;
#endif
vec2 Q1ko(){
#ifdef Q93b
if(Qnu4<=0.5)return vec2(0.0);vec2 Q02t=Qmll.xy/Qmll.w;vec2 s=vec2(Q02t.x,-Q02t.y)-0.5*abs(vec2(dFdx(Q02t.x),dFdy(Q02t.y)));s.y/=Qq0y;vec2 Qop3=(viewMatrix*vec4(Q67v-Qigb,0.0)).xy;s=mix(s,Qop3,Qf5d);float v=Q8kc!=0.0?Q67v.y:s.y;float depth=max(-(viewMatrix*vec4(Qigb,1.0)).z-Qif4,1.0);return mix(1.0,depth,Q5iw)*vec2(s.x,v);
#else
return vec2(0.0);
#endif
}
#ifdef Q322
uniform float Qg4j;
#endif
vec2 Qem9(){
#ifdef Q322
if(Qg4j<=0.5)return vec2(0.0);vec2 d=vUv-0.5;float r=d.x/d.y;float Q7pv=abs(r);bool Qql0=Q7pv<1.0;float t=Qql0?Q7pv:1.0/Q7pv;float t2=t*t;float Q44q=(0.087293*t2-0.301895)*t2+1.0;float a=Qql0?Q44q*t:1.570796-Q44q*t;a=r<0.0? -a:a;if(d.y<0.0)a+=d.x>=0.0?3.141593: -3.141593;return vec2((a+3.141593)*0.159155,2.0*sqrt(dot(d,d)));
#else
return vec2(0.0);
#endif
}vec4 Q7z1(sampler2D t,vec2 uv){return texture2D(t,vec2(uv.x,1.0-uv.y));}vec4 Q9q0(vec4 t,float Qb9x){return mix(t,vec4(1.0,1.0,1.0,t.r),Qb9x);}vec2 Q5jn(vec4 t,float Qw0b,float Q1oz,float Q71d,float Qyrx){float s=t.x*(1.0+Qw0b)-Qw0b;return Q1oz!=0.0?(vec2(s*t.a,t.y)*2.0-1.0)*Q71d:s*vec2(Q71d,Qyrx);}uniform float Qw81;uniform float Qu00;uniform float Qw5k;uniform float Qxig;uniform float Qidt;float Q4q8(){if(Qw81==0.0)return 1.0;float z=abs((viewMatrix*vec4(Q67v,1.0)).z);return clamp((z-Qu00)/(Qw5k-Qu00),0.0,1.0)*clamp((z-Qxig)/(Qidt-Qxig),0.0,1.0);}
#ifdef Qu3x
uniform sampler2D Qt65;uniform float Qkud;uniform float Qh6i,Q01o;uniform mat4 projectionMatrix;
#endif
float Qq3i(){
#ifdef Qu3x
if(Qkud<0.5)return 1.0;if(Qkud>1.5)return 0.0;vec4 Q8vo=viewMatrix*vec4(Q67v,1.0);vec4 Qabf=projectionMatrix*Q8vo;vec2 Quak=Qabf.xy/Qabf.w*0.5+0.5;float Q02t=texture2D(Qt65,Quak).x*2.0-1.0;float Q8mx=isOrthographic?(Q02t-projectionMatrix[3][2])/projectionMatrix[2][2]:projectionMatrix[3][2]/(Q02t+projectionMatrix[2][2]);return clamp((abs(Q8mx)-abs(Q8vo.z)+Q01o)/Qh6i,0.0,1.0);
#else
return 1.0;
#endif
}uniform float Qp0h;void Q2et(vec3 rgb,float a){rgb=clamp(rgb,0.0,1000.0);bool Q0dt=false;
#ifdef Qcdb
Q0dt=Qp0h==2.0;
#endif
gl_FragColor=vec4(Q0dt?rgb:rgb*a,1.0);
#include <tonemapping_fragment>
#include <colorspace_fragment>
vec3 Qoc0=gl_FragColor.rgb;if(Q0dt)Qoc0=Qoc0*a+(1.0-a);gl_FragColor=vec4(Qoc0,a*max(1.0-Qp0h,0.0));}
