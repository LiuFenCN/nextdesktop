
uniform sampler2D Qjtb;uniform vec4 Q6ax,Qypx,Qlvc,Qhz8;uniform float Q6z4;
#if Qhd2 > 0
uniform sampler2D Qsrf;uniform vec4 Qaq6,Qns2,Qb38,Qmvm,Qawh;uniform float Qxel,Qt4c,Q8g3;
#endif
#if Qhd2 > 1
uniform sampler2D Qdik;uniform vec4 Q8dr,Q0np,Q4cz,Qyem,Qlpl;uniform float Qy2n,Qbrk,Q9kc,Q8sm;
#endif
#if Qhd2 > 2
uniform sampler2D Qvqm;uniform vec4 Qtun,Q3ng,Qf52,Q93c,Qykv;uniform float Q8rq,Qgns,Qgan,Qsz1;
#endif
#if Qhd2 > 3
uniform sampler2D Q0wh;uniform vec4 Qceu,Qy6z,Qbdu,Qdj8,Qvlb;uniform float Qbtl,Qazu,Quic,Q4ze;
#endif
#if Qhd2 > 4
uniform sampler2D Qudr;uniform vec4 Qywy,Qjuv,Q0an,Qsox,Qv5c;uniform float Qvbr,Qh5a,Qihe,Qhsr;
#endif
uniform vec4 Q1bs;uniform vec4 Q4qs;uniform vec4 Qnu6;uniform vec4 Qk75;uniform float Qa0h,Qj4y,Qm03;uniform float Q00a,Q3lu;uniform float Qcho,Qc27;uniform float Qkmi,Qtiz,Q3p6,Qp4p,Q8g8;uniform float Qwlx,Qvpy,Q63w,Qmyf;uniform float Q40j,Q2u7,Qomb,Qbde;uniform float Q3a1,Qs9q;uniform float Q2vr,Qadf,Qabm;uniform float Q6rq,Qhdr,Qk6c,Qox8;vec4 Q7z1(sampler2D t,vec2 uv,float Q9yc){return texture2D(t,vec2(uv.x,1.0-uv.y),Q9yc);}void Qgxa(vec4 s,vec4 Qqmw,float Qksg,inout float Qn8b,inout vec4 Q23y,inout vec4 Qytw,inout float Qqef){Qn8b+=s.x*Qqmw.y;Q23y+=s*Qqmw.z;Qytw+=s*Qqmw.w;Qqef+=s.x*Qksg;}void main(){vec2 Qi0s=Qem9();vec2 Qkno=Q1ko();vec4 Q4d0=(Qa0h!=0.0?vec4(1.0):vColor)*Q1bs*vec4(vec3(Qj4y),Qm03);vec2 dist=vec2(0.0);float Qn8b=1.0-Qp4p;vec4 Q23y=vec4(1.0-Q3p6);vec4 Qytw=vec4(0.0);float Qqef=0.0;
#if Qhd2 > 0
vec4 Qwc7=Q9q0(Q7z1(Qsrf,Qvcj(Qaq6,Qns2,Qb38,Qmvm,Qi0s,Qkno,Q5oc.y),Q8g3),Qt4c);
#ifdef Q7l3
vec4 Qznb=Qwc7;
#else
vec4 Qznb=vec4(Qwc7.xy*Qawh.x,0.0,Qwc7.w*Qawh.x)+(1.0-Qkmi);
#endif
if(Qawh.x!=0.0)dist=Q5jn(Qznb,Qwlx,Qvpy,Q63w,Qmyf);
#ifdef Qlns
dist*=Q5oc.w;
#endif
Qgxa(Qwc7,Qawh,Qxel,Qn8b,Q23y,Qytw,Qqef);
#endif
#if Qhd2 > 1
vec4 Q25w=Q9q0(Q7z1(Qdik,Qvcj(Q8dr,Q0np,Q4cz,Qyem,Qi0s,Qkno,Q5oc.y)+dist*Q9kc,Q8sm),Qbrk);vec4 Qmht=vec4(Q25w.xy*Qlpl.x,0.0,Q25w.w*Qlpl.x)+(1.0-Qkmi*Qtiz);
#ifdef Qlns
if(Qlpl.x!=0.0)dist+=Q5jn(Qmht,Qwlx,Q40j,Q2u7,Qomb)*Q5oc.w;
#else
if(Qlpl.x!=0.0)dist+=Q5jn(Qmht,Qwlx,Q40j,Q2u7,Qomb);
#endif
Qgxa(Q25w,Qlpl,Qy2n,Qn8b,Q23y,Qytw,Qqef);dist*=mix(1.0,Qn8b,Qlpl.y*Q3a1*Qbde);
#endif
#if Qhd2 > 2
vec4 Q9ih=Q9q0(Q7z1(Qvqm,Qvcj(Qtun,Q3ng,Qf52,Q93c,Qi0s,Qkno,Q5oc.y)+dist*Qgan,Qsz1),Qgns);Qgxa(Q9ih,Qykv,Q8rq,Qn8b,Q23y,Qytw,Qqef);dist*=mix(1.0,Qn8b,Qykv.y*Q3a1*Qbde);
#endif
#if Qhd2 > 3
vec4 Q7w7=Q9q0(Q7z1(Q0wh,Qvcj(Qceu,Qy6z,Qbdu,Qdj8,Qi0s,Qkno,Q5oc.y)+dist*Quic,Q4ze),Qazu);Qgxa(Q7w7,Qvlb,Qbtl,Qn8b,Q23y,Qytw,Qqef);dist*=mix(1.0,Qn8b,Qvlb.y*Q3a1*Qbde);
#endif
#if Qhd2 > 4
vec4 Qzpx=Q9q0(Q7z1(Qudr,Qvcj(Qywy,Qjuv,Q0an,Qsox,Qi0s,Qkno,Q5oc.y)+dist*Qihe,Qhsr),Qh5a);Qgxa(Qzpx,Qv5c,Qvbr,Qn8b,Q23y,Qytw,Qqef);dist*=mix(1.0,Qn8b,Qv5c.y*Q3a1*Qbde);
#endif
vec4 Qzj6=Q9q0(Q7z1(Qjtb,Qvcj(Q6ax,Qypx,Qlvc,Qhz8,Qi0s,Qkno,Q5oc.x)+dist*Qcho,Q6z4),Qc27);Q4d0*=Qzj6;vec4 Qldd=Q4d0*Q23y;vec3 rgb=Qldd.rgb+clamp((Q4d0.a*Q23y.a+Qytw.a)*Q4qs.a,0.0,1.0)*Qytw.rgb*Q4qs.rgb;float a=Qldd.a;if(Q8g8!=0.0){float Q75k=Q3a1*Qs9q;float Qdcj=(Q5oc.z+Qadf)*2.02-0.01;float d=Qqef-((Qn8b*Q75k+1.0-Q75k)*Qdcj-1.0);float Qnuz=clamp((Qabm-d)*Q2vr,0.0,1.0);rgb=mix(rgb,Qnuz*Qnu6.rgb*Qj4y,Qnuz);a=clamp(d*Q2vr,0.0,1.0)*Qldd.a;}
#ifdef Q1zv
a=clamp(a,0.0,1.0);vec3 V=normalize(cameraPosition-Q67v);float Q425=pow(clamp(dot(V,Qpyr)+Q6rq,0.0,1.0),Qhdr);float F=mix(1.0-Q425,Q425,Qk6c);rgb=mix(rgb,Qk75.rgb,F*Qk75.a);a*=mix(1.0,F,Qox8);
#endif
rgb+=max(rgb-Q00a,0.0)*Q3lu;a=clamp(Q4q8()*(a*Qq3i()),0.0,1.0);Q2et(max(rgb,0.0),a);}
