;vec3 Qr0s(vec3 Qqmw,float Q7ao,vec3 Qt7f){float w=0.05+0.6*Q7ao*Q7ao;float Qf63=mix(Qz54,Qmxq,smoothstep(-0.5-w,0.5+w,Qqmw.y));vec3 Qwxf=normalize(vec3(Qt7f.x,max(Qt7f.y,0.3),Qt7f.z));float Qu4d=smoothstep(Q5ua-w,Q5ua+0.5*w,dot(Qqmw,Qwxf))*Qkfu/(1.0+6.0*Q7ao*Q7ao);return vec3(Qf63+Qu4d);}
#endif
#ifdef Q118
#include <cube_uv_reflection_fragment>
uniform sampler2D Qz36;uniform float Qse7;vec3 Qrtx(vec3 Qqmw,float Q7ao){float mip=clamp(1.2*log2(max(Q7ao,0.001))+5.0,0.0,6.0);float Q6ik=(1.7-sqrt(2.89-2.8*mip/6.0))/1.4;float c=cos(Qse7);float s=sin(Qse7);vec3 dir=vec3(c*Qqmw.x-s*Qqmw.z,Qqmw.y,s*Qqmw.x+c*Qqmw.z);return textureCubeUV(Qz36,dir,Q6ik).rgb;}
#endif
#ifdef Qv8a
uniform vec3 Q6cx;uniform float Qeat;uniform vec2 Qspm;vec3 Qrga(vec3 N,vec3 V,float Q23y){vec3 Qq7n=vec3(viewMatrix[0][2],viewMatrix[1][2],viewMatrix[2][2]);vec3 D=normalize(cross(vec3(Qspm,0.0),Qq7n));float w=Qeat;float Qi5y=smoothstep(0.8-0.6*w,0.9-0.4*w,1.0-abs(dot(N,V)));float Qpnb=clamp(dot(Q8m6(),D)+1.0,0.0,1.0);return Qi5y*Q6cx*min(Qpnb,Q23y)*clamp(dot(D,N),0.0,1.0)*0.25;}
#endif
vec3 Qz0g(vec3 Qdpm,float Q7ao,float Qjax){float r2=Q7ao*Q7ao;float Q74t=r2*r2*r2;float v2=Qjax*Qjax;float v3=v2*Qjax;float x=(0.036546+3.32707*Qjax+(9.0632-9.04756*Qjax)*r2)/(1.0+3.59685*v2-1.36772*v3+(9.04401-16.3174*v2+9.22949*v3)*r2+(5.56589+19.7886*v2-20.2123*v3)*Q74t);float y=(0.99044-1.28514*Qjax+(1.29678-0.755907*Qjax)*r2)/(1.0+2.92338*Qjax+59.4188*v3+(20.3225-27.0302*Qjax+222.592*v3)*r2+(121.563+626.13*Qjax+316.627*v3)*Q74t);vec3 Q4aw=Qdpm*x+y;float e=x+y;return Q4aw*(1.0+Qdpm*(1.0-e)/e);}
#ifdef Qa2j
uniform float Q23g;vec3 Quea(vec3 N,vec3 V,vec3 Quh1,vec3 Qq7n,vec4 g,vec3 Qkl5,out vec3 Qn4q){float Q7ao=1.0-g.a;float a=Q9k3(N,max(Q7ao*Q7ao,0.007812));float a2=a*a;vec3 Qqqr=normalize(Quh1+2.0*normalize(vec3(Qq7n.x,Quh1.y,Qq7n.z))+3.0*V);float Qpzu=dot(N,Qqqr);float Qtyw=Qpzu*Qpzu*(a2-1.0)+1.0;Qtyw*=Qtyw;float D=Qtyw!=a2?a2/Qtyw:1.0;float Qjax=clamp(dot(N,V),0.0,1.0);float Qkpo=clamp(D*0.5/(2.0*Qjax+a+0.0001)-0.000061,0.0,20.0);vec3 Qdpm=mix(vec3(0.04*g.g),Qkl5,g.r);Qn4q=Qdpm;
#ifdef Qped
Qn4q*=g.b;
#endif
#if defined(Q4f1) && !defined(Qsuu)
float u=mix(D*(a2+0.0001),Qjax*Qjax,Q23g);Qdpm*=texture2D(Qof2,vec2(u,1.0-Q7ao*(1.0-g.r))).rgb;Qn4q=mix(Qn4q,Qdpm,Q23g);
#endif
Qne3=Qdpm;Q2of=a;Qv75=Q7ao;Qmfy=g.r;return Qkpo*Qdpm;}
#endif
#ifdef Qmby
uniform sampler2D Qb3y;uniform vec4 Q0bn;uniform float Qf5v;
#endif
#ifdef Qnes
uniform sampler2D Qkfx;uniform vec3 Qkyj;uniform vec3 Qof1;varying vec2 Qjbn;
#endif
#ifdef Qszw
uniform sampler2D Qua9;uniform vec4 Q70n;uniform vec3 Qay2;uniform float Qiir;uniform float Qu12;float Q2wu(vec3 Qg25,vec3 V){
#ifdef Qmc3
vec3 N=Qg25;
#else
vec3 N=Qk0u;
#endif
vec2 Q2op=vec2(vUv.x,1.0-vUv.y);vec3 Qj3c=dFdx(Q67v);vec3 Qgtv=dFdy(Q67v);vec2 Qvbl=dFdx(Q2op);vec2 Qpdr=dFdy(Q2op);vec3 Qfrr=cross(Qgtv,N);vec3 Q52q=cross(N,Qj3c);vec3 T=Qfrr*Qvbl.x+Q52q*Qpdr.x;vec3 B=Qfrr*Qvbl.y+Q52q*Qpdr.y;float Q7su=inversesqrt(max(max(dot(T,T),dot(B,B)),1e-20));vec3 Qa7r=normalize(vec3(dot(T*Q7su,V),dot(B*Q7su,V),dot(N,V)));vec2 Qo7u=Q2op*Q70n.xy+Q70n.zw;vec2 Q45w=dFdx(vUv);vec2 Qv6q=dFdy(vUv);float n=min(20.0,Qu12);float Qs1w=1.0/n;vec2 Qovf= -(Qa7r.xy/max(Qa7r.z,0.001))*Qiir*Qs1w;vec2 Quue=Qovf;float Qij1=1.0-Qs1w;vec2 Q8p3=vec2(0.0);float Q1mi=0.0;float Qso9=1.0;float Qujp=0.0;bool Qs40=false;for(int i=0;i<21;i++){if(float(i)>=n+1.0)break;vec2 Q44q=Qo7u+Quue;Qujp=textureGrad(Qua9,vec2(Q44q.x,1.0-Q44q.y),Q45w,Qv6q).r;if(Qij1<Qujp){Qs40=true;break;}Q8p3=Quue;Q1mi=Qujp;Qso9=Qij1;Quue+=Qovf;Qij1-=Qs1w;}if(!Qs40)Qujp=Q1mi;float Qggq=Q1mi-Qso9;float Qi2l=Qggq-(Qujp-Qij1);vec2 Q44q=Qo7u+Q8p3+Qovf*(abs(Qi2l)>1e-6?Qggq/Qi2l:0.0);return texture2D(Qua9,vec2(Q44q.x,1.0-Q44q.y)).r;}
#endif
#ifdef HAS_MATCAP
uniform float Qkac;vec2 Qs1p(vec3 N,vec3 V){vec2 Q2op=vec2(vUv.x,1.0-vUv.y);vec2 f=fract(Q2op);float w=Qy2h(5.0*(0.25-dot(f-0.5,f-0.5)));
#ifdef Qmcu
vec3 T=normalize(Qrog.xyz);vec3 B=cross(N,T)*Qrog.w;
#else
vec3 Qj3c=dFdx(Q67v);vec3 Qgtv=dFdy(Q67v);vec2 Qvbl=dFdx(Q2op);vec2 Qpdr=dFdy(Q2op);vec3 p2=cross(Qgtv,N);vec3 p1=cross(N,Qj3c);vec3 T=normalize(p2*Qvbl.x+p1*Qpdr.x);vec3 B=normalize(p2*Qvbl.y+p1*Qpdr.y);
#endif
vec3 Q3r5=normalize(vec3(dot(T,V),dot(B,V),dot(N,V)));Q2op-=Q3r5.xy*Qkac*vec2(1.0,0.25)*w;return vec2(Q2op.x,1.0-Q2op.y);}
#endif
#ifdef Q42s
uniform sampler2D Qnnb;uniform vec4 Qnni;uniform vec4 Q741;uniform vec4 Qe63;uniform float Ql5k;vec3 Q3sf(vec3 Qkl5){vec2 uv=vec2(vUv.x,1.0-vUv.y);float Qo93=Q741.z;float Qoer=clamp(Qo93-1.0,0.0,1.0);vec2 Qagz=0.5-abs(uv-Q741.w);vec2 Qdyk=mix(vec2(Qagz.x,uv.y),vec2(uv.x,Qagz.y),Qoer);vec2 c=Qe63.xy;vec2 Q3f9=mix(vec2(0.5*c.x-0.25,c.y),vec2(c.x,0.5*c.y-0.25),Qoer);bool Qa81=Qo93>0.5;vec2 Q44q=(Qa81?Qdyk-Q3f9:uv-c)-0.5;Q44q*=(1.0-2.0*Qe63.zw)/Q741.x;float Qida=6.283185*Q741.y;float s=sin(Qida);float Q75k=cos(Qida);vec2 Qojb=clamp(vec2(Q44q.x*Q75k+Q44q.y*s,Q44q.y*Q75k-Q44q.x*s)+0.5,0.0,1.0);vec4 Qsb7=texture2D(Qnnb,vec2(Qojb.x,1.0-Qojb.y));float Q5m2=min(Qkl5.r,min(Qkl5.g,Qkl5.b));float Qn8b=(Ql5k>=Q5m2?1.0:0.0)*Qsb7.a*Qnni.a;return mix(Qkl5,Qsb7.rgb*Qnni.rgb,Qn8b);}
#endif
void main(){vec2 Qpby=vUv;
#ifdef HAS_MATCAP
Qpby=Qs1p(normalize(Qpyr),normalize(cameraPosition-Q67v));
#endif
vec4 Qtm4=Q8gc(Q7b0(Qj7a,Q9dl,Qd76,Qpby),vUv);
#ifdef Q42s
Qtm4.rgb=Q3sf(Qtm4.rgb);
#endif
#ifdef Qnes
vec4 Qefq=texture2D(Qkfx,Qjbn);float Q5t1=Q7b0(Qj7a,vec3(1.0),1.0,vUv).a;Qtm4.a=Qd76*Qefq.a;Qtm4.rgb*=mix(Qkyj,vec3(1.0),Qefq.g)*mix(Qof1,vec3(1.0),Qefq.b);
#endif
#if defined(Qcn3) && defined(ALPHA_TO_COVERAGE)
float Q6ii=smoothstep(Qjsh,Qjsh+max(fwidth(Qtm4.a),1e-4),Qtm4.a);if(Q6ii==0.0)discard;
#elif defined(Qcn3)
if(Qtm4.a<Qjsh)discard;
#endif
#ifdef Qmby
vec2 Q0cy=vec2(vUv.x,1.0-vUv.y)*Q0bn.xy+Q0bn.zw;vec3 Qomx=texture2D(Qb3y,vec2(Q0cy.x,1.0-Q0cy.y)).rgb;Qtm4.rgb=mix(Qtm4.rgb,1.0-(1.0-Qtm4.rgb)*(1.0-Qomx),Qf5v);
#endif
float Qep3=Q8z6(Q67v,vUv);vec3 N=normalize(Qpyr);float Qk0f=1.0;
#ifdef DOUBLE_SIDED
Qk0f=gl_FrontFacing?1.0:Qt44;
#endif
Qk0u=N*Qk0f;
#ifdef Q1o2
vec4 split=texture2D(Qbji,vUv)*2.0-1.0;float Qjm2=sqrt(max(1.0-min(dot(split.xy,split.xy),1.0),0.0));float Q276=sqrt(max(1.0-min(dot(split.zw,split.zw),1.0),0.0));vec3 Qv80=Qrog.xyz;vec3 Qrxd=cross(N,Qv80)*Qrog.w;vec2 Q28n=split.zw*Q8lc;vec3 Q47p=normalize(Q28n.x*Qv80+Q28n.y*Qrxd+Q276*N);vec2 Qgqm=split.xy*Qvb1;N=normalize(Qgqm.x*Qv80+Qgqm.y*Qrxd+Qjm2*N);
#endif
#ifdef Q39o
vec4 Qkaw=texture2D(Qgbd,vUv);vec2 Q2dh=vec2(Qkaw.r*Qkaw.a,Qkaw.g)*2.0-1.0;float Qo8r=sqrt(max(1.0-min(dot(Q2dh,Q2dh),1.0),0.0));Q2dh*=Qvb1;vec3 Q8kw=Qrog.xyz;vec3 Qv8h=cross(N,Q8kw)*Qrog.w;N=normalize(Q2dh.x*Q8kw+Q2dh.y*Qv8h+Qo8r*N);
#endif
N*=Qk0f;
#ifndef Q1o2
vec3 Q47p=N;
#endif
vec3 Quh1=normalize(Qwtg);vec3 V=normalize(cameraPosition-Q67v);vec3 Qt8q=normalize(Quh1+V);float Qnjh=dot(N,Quh1);float Qf66=clamp(dot(N,V),0.0,1.0);float Qo18=clamp(dot(N,Qt8q),0.0,1.0);
#ifdef Qih1
#ifdef Qe5p
vec2 Qi1q=vec2(vUv.x,1.0-vUv.y);vec2 Qauc=fract(Qi1q);float Qs9w=dot(Qauc-0.5,Qauc-0.5)<0.25?1.0:0.0;
#endif
#ifdef HAS_MATCAP
vec3 Qvfr=N;vec3 Ql8r=dFdx(Q67v);vec3 Qm38=dFdy(Q67v);vec2 Q7zk=dFdx(Qi1q);vec2 Q7os=dFdy(Qi1q);vec3 Qd2d=cross(Qm38,N);vec3 Qtb7=cross(N,Ql8r);vec3 Qfq5=Qd2d*Q7zk.x+Qtb7*Q7os.x;vec3 Qcbo=Qd2d*Q7zk.y+Qtb7*Q7os.y;Qfq5*=inversesqrt(max(dot(Qfq5,Qfq5),1e-20));Qcbo*=inversesqrt(max(dot(Qcbo,Qcbo),1e-20));vec2 Q1tn=Qauc*2.0-1.0;vec3 Qglo=vec3(-Q1tn*Qa63,sqrt(1.0-min(dot(Q1tn,Q1tn),1.0)));vec3 Q5xj=Qs9w>0.5?vec3(-Qglo.xy*0.125,Qglo.z):vec3(0.0,0.0,1.0);N=normalize(Qfq5*Q5xj.x+Qcbo*Q5xj.y+Qvfr*Q5xj.z);
#endif
vec3 Qcdt=normalize(Qfpv[1]);vec3 Q2yp=Quh1-Qcdt*dot(Quh1,Qcdt);if(dot(Q2yp,Q2yp)>1e-8)Quh1=normalize(Q2yp);Qt8q=normalize(Quh1+V);Qnjh=dot(N,Quh1);Qf66=clamp(dot(N,V),0.0,1.0);Qo18=clamp(dot(N,Qt8q),0.0,1.0);
#ifdef Qe5p
vec3 Qpma=mix(Q6e7,vec3(1.0),Qs9w)*mix(vec3(1.0),Qaax,Qtm4.a);
#else
vec3 Qpma=vec3(1.0);
#endif
#endif
#ifdef Qjrh
#ifdef Qnes
vec4 Qdx2=texture2D(Q514,Qjbn);Qdx2.b=min(Qdx2.b,Q5t1);
#else
vec4 Qdx2=texture2D(Q514,vUv);
#endif
#endif
#ifdef Qf17
float Q7f2=Q7s9(Q67v,Qk0u);
#endif
#if defined(Qkjp) && defined(Qigr)
float x=clamp(Qnjh+Qx57,-1.0,1.0);float Qnvg=Qdc6;
#ifdef Qasm
vec4 Q23y=vec4(1.0);
#ifdef Qacq
Q23y=texture2D(Qqm5,vUv);
#endif
x=mix(Qx14(Quh1),x,Q23y.g);Qnvg=Qv1s(Q23y);
#endif
float Q9dz=clamp(0.85*(1.0-Qf66)*Qnvg,0.0,1.0);vec4 Quhs=texture2D(Q6s8,vec2(clamp(x*0.5+0.5,0.002,0.998),0.5));
#ifdef Qf17
float Qh8m=1.0;float Qmhd=1.0;
#ifdef Qasm
float Q0jk=clamp(1.5-2.0*Qbl9(),0.0,1.0);Q0jk=Q0jk*Q0jk*(3.0-2.0*Q0jk);Qh8m=max(Q23y.b*Q0jk,Q23y.g);Qmhd=Q23y.g;
#endif
float Qtal=mix(1.0,Q7f2,Qh8m);float Qq0u=min(Qtm4.a,min(Qtal,Quhs.a));float Qliy=Qtm4.a*mix(1.0,Qtal,Qmhd);
#else
float Qq0u=min(Qtm4.a,Quhs.a);float Qliy=Qtm4.a;
#endif
#ifdef Qsfa
vec3 Qsa1=Q11p(Qtm4.rgb);
#else
vec3 Qsa1=Qxt8(Qtm4.rgb,Qcd0)*Qg60;
#endif
Q9aw=Qsa1*0.96;Qsa1*=0.96*Q5jt;vec3 Qb4g=Qtm4.rgb*mix(vec3(1.0),Qx3x,Q9dz)*0.96;Qra8=Qb4g;float Q9vt=Q81c(0.65*Qsa1);vec3 Qb4t=mix(Q9vt+1.2*(0.65*Qsa1-Q9vt),Qsa1,clamp(Qliy+Quhs.a,0.0,1.0));Qb4t=mix(Qb4t,Qb4g,Qq0u);float Q5mi=max(Quhs.r,max(Quhs.g,Quhs.b))-min(Quhs.r,min(Quhs.g,Quhs.b));vec3 color=Qb4t*mix(vec3(1.0),Quhs.rgb,Q5mi);color*=clamp(Q81c(Qb4t)/max(Q81c(color),0.001),0.0,1.5);vec3 Q9ij=Qpg7*Qbp1;vec3 Q0ab=mix(Qrgw,vec3(1.0),Qq0u)*Qkxp*Qyug*Qpg7+mix(vec3(Q81c(Q9ij)),Q9ij,Qq0u);vec3 Qd66=color;color*=Q0ab;
#ifdef Qs9l
vec2 Qppm=vUv+vec2(-dot(V,Q5cn),0.0)*Qb5q.x;color+=texture2D(Qli6,Qppm).rgb*Q0ab*mix(Q5jt,1.0,Qq0u)*(0.5+0.5*Qq0u);
#endif
vec3 Qkp6=N;vec4 Qff8=vec4(1.0,1.0,1.0,0.0);
#ifdef Qasm
Qff8=Q23y;vec3 Qh8z=Q67v-Qeld;Qkp6=normalize(vec3(Qh8z.x,0.000061,Qh8z.z));
#endif
vec3 Qu2y=vec3(viewMatrix[0][2],viewMatrix[1][2],viewMatrix[2][2]);vec2 Q59a=vec2(dot(Qu2y,Q5cn),dot(Qu2y,Qwsf));float Q3fa=Q59a.y/max(length(Q59a),1e-4);float Qnpn=clamp((abs(Q3fa)-0.9)*10.0,0.0,1.0);Qnpn=Qnpn*Qnpn*(3.0-2.0*Qnpn);vec3 Qsci=normalize(mix(Qkp6,N,Qff8.g));vec3 Qn4w=Qtm4.rgb*0.96;Qbjk=Qff8.g;float Q85w=Qhxe.g;
#ifdef Qasm
Q85w*=Qff8.g;
#endif
Qne3=mix(vec3(0.04*Q85w),Qtm4.rgb,Qhxe.r);Qv75=1.0-Qhxe.a;Q2of=Q9k3(N,max(Qv75*Qv75,0.007812));Qmfy=Qhxe.r;vec3 Qquo=vec3(viewMatrix[0][2],viewMatrix[1][2],viewMatrix[2][2]);vec3 Qqm1=normalize(Quh1+2.0*normalize(vec3(Qquo.x,Quh1.y,Qquo.z))+3.0*V);float Qm29=dot(N,Qqm1);float Q4ha=Q2of*Q2of;float Qjhx=Qm29*Qm29*(Q4ha-1.0)+1.0;Qjhx*=Qjhx;float Qmue=Qjhx!=Q4ha?Q4ha/Qjhx:1.0;float Qz0w=clamp(Qmue*0.5/(2.0*Qf66+Q2of+0.0001)-0.000061,0.0,20.0);color+=Q0ab*(0.5+0.5*Qq0u)*mix(Q5jt,1.0,Qq0u)*Qz0w*Qne3;
#else
float Qv5y=clamp(Qnjh+Qx57,-1.0,1.0)*0.5+0.5;
#ifdef Qasm
float Qlgb=1.0;
#ifdef Qacq
Qlgb=1.0-texture2D(Qqm5,vUv).g;
#endif
Qv5y=mix(Qv5y,Qocf(Quh1),Qlgb);
#endif
#ifdef Qsfa
vec3 Qoyd=Q11p(Qtm4.rgb);
#else
vec3 Qoyd=Qxt8(Qtm4.rgb,Qcd0)*Qg60;
#endif
#ifdef Q0ap
float Qtrx=2.0*clamp(Qtm4.a+1.0-Q35c.a,0.0,1.0);float Qb57=mix(Q1ae.x,Q1ae.y,min(pow(1.05-Qf66,Qtrx),1.0));Qtm4.rgb=mix(Qtm4.rgb*Qf1x,Q35c.rgb,Qb57);Qoyd=mix(Qoyd*Qf1x,Q35c.rgb,Qb57);
#endif
Q9aw=Qoyd*0.96;Qra8=Qtm4.rgb*0.96;Qoyd*=0.96*Q5jt;float Qbrb=clamp(N.y+0.15,0.0,1.0)*1.5+0.5;
#ifdef Qih1
Qbrb=clamp(normalize(vec3(N.x,0.000061,N.z)).y+0.15,0.0,1.0)*1.5+0.5;
#endif
vec3 Qqff=Qjf5*Qbp1;
#ifdef Qigr
float Q23y=1.0;
#if defined(Qjrh) && !defined(Qped)
Q23y=Qdx2.b;
#endif
vec4 Quhs=texture2D(Q6s8,vec2(clamp(Qv5y,0.002,0.998),0.5));vec3 Qlzr=vec3(viewMatrix[0][2],viewMatrix[1][2],viewMatrix[2][2]);float Qyxr=texture2D(Q6s8,vec2(clamp(dot(N,Qlzr)*0.5+0.5,0.002,0.998),0.5)).a;
#ifdef Qf17
float Qq0u=min(Quhs.a,min(Q23y,Q7f2));float Qft6=Qyxr*Q23y*Q7f2;
#else
float Qq0u=min(Quhs.a,Q23y);float Qft6=Qyxr*Q23y;
#endif
vec3 Qsa1=Qoyd;vec3 Qb4g=Qtm4.rgb*0.96;
#ifdef Qih1
Qb4g*=Qpma*(1.0-Qhxe.r);Qsa1*=1.0-Qhxe.r;Qra8=Qb4g;Q9aw*=1.0-Qhxe.r;
#endif
float Q9vt=Q81c(0.65*Qsa1);vec3 Qb4t=mix(Q9vt+1.2*(0.65*Qsa1-Q9vt),Qsa1,clamp(Quhs.a+Qft6,0.0,1.0));Qb4t=mix(Qb4t,Qb4g,Qq0u);float Q5mi=max(Quhs.r,max(Quhs.g,Quhs.b))-min(Quhs.r,min(Quhs.g,Quhs.b));vec3 color=Qb4t*mix(vec3(1.0),Quhs.rgb,Q5mi);color*=clamp(Q81c(Qb4t)/max(Q81c(color),0.001),0.0,1.5);
#elif defined(Qtfs) || defined(Qq9p)
vec4 g=Qhxe;
#ifdef Qjrh
g=Qdx2;
#endif
#ifdef Qq9p
g.r=0.0;
#endif
float Q75k=0.96*(1.0-g.r);float Q5dn=max((clamp(Qnjh+Qx57,-1.0,1.0)-0.25)*1.333333,0.0);float s=Q5dn*Q5dn*(3.0-2.0*Q5dn);vec3 Qq7n=vec3(viewMatrix[0][2],viewMatrix[1][2],viewMatrix[2][2]);float Q02b=clamp((dot(N,Qq7n)-0.25)*1.333333,0.0,1.0);float Qu6g=Q02b*Q02b*(3.0-2.0*Q02b);float Qphj=1.0;
#ifdef Qf17
Qphj=Q7f2;
#endif
#ifdef Qped
float Qq0u=min(s,Qphj);float Qft6=Qu6g*Qphj;
#else
float Qq0u=min(s,min(g.b,Qphj));float Qft6=Qu6g*g.b*Qphj;
#endif
vec3 Qsa1=Qoyd*(1.0-g.r);vec3 Qb4g=Qtm4.rgb*Q75k;Q9aw*=1.0-g.r;Qra8=Qb4g;float Q9vt=Q81c(0.65*Qsa1);vec3 Qb4t=mix(Q9vt+1.2*(0.65*Qsa1-Q9vt),Qsa1,clamp(s+Qft6,0.0,1.0));vec3 color=mix(Qb4t,Qb4g,Qq0u);
#else
float Qq0u=smoothstep(0.48,0.52,Qv5y);
#ifdef Qf17
Qq0u=min(Qq0u,Q7f2);
#endif
vec3 color=mix(Qoyd,Qtm4.rgb,Qq0u);
#endif
vec3 Qd66=color;vec3 light=mix(Qrgw,vec3(1.0),Qq0u)*Qbrb*Qyug*Qjf5+mix(vec3(Q81c(Qqff)),Qqff,Qq0u);color*=light;
#if defined(Q8g4) && defined(Qczv)
Qt4d=vec4(1.0);
#ifdef Qjrh
Qt4d=Qdx2;
#endif
mat3 Qytd=Qfpv;vec3 Q5fn=normalize(Qytd[0]);vec3 Q3do=normalize(Qytd[2]);vec3 Qjqm=normalize(Qytd*vec3(Qzs4,1.0,0.0));vec3 Qyux=cross(Q47p,Qjqm);vec3 Qmve=cross(Q47p,Qyux);
#ifdef Qmcu
#ifdef Qjrh
float Qlb3=Qdx2.r;
#else
float Qlb3=Qhxe.r;
#endif
Qmve=cross(Q47p,mix(Qyux,-Qrog.xyz,Qlb3))*mix(1.0,-Qrog.w,Qlb3);
#endif
vec2 Quab=vec2(dot(Q47p,Q5fn),dot(Q47p,Q3do));vec2 Qtf2=vec2(dot(V,Q5fn),dot(V,Q3do));Quab*=inversesqrt(max(dot(Quab,Quab),1e-8));Qtf2*=inversesqrt(max(dot(Qtf2,Qtf2),1e-8));Q2y4=pow(clamp(dot(Quab,Qtf2),0.0,1.0),Q5kq.w);vec3 Qoad=Q5fn*dot(V,Q5fn)+normalize(Qytd[1])*Quh1.y+Q3do*dot(V,Q3do);vec3 Qa6o=normalize(normalize(2.0*Qoad+Quh1)+V);Qavm=normalize(Q47p*(2.0*Q5kq.x-1.0)+Qmve);Q0e2=0.2*Qt4d.g*Q5kq.z;vec3 Q81z=Q8fx(Qa6o);
#ifdef Qtvs
vec2 Qsd3=vec2(vUv.x,1.0-vUv.y)*Q50i.xy+Q50i.zw;float Q4tg=texture2D(Q1dd,vec2(Qsd3.x,1.0-Qsd3.y)).r;float Qkpf=ceil(max(fract(vUv.x*Qdex.y)-0.5,0.0));float Qqq2=mix(Qkpf,1.0-Q4tg,Qdex.x)*Qdex.w+(1.0-Qdex.w);Qqq2=mix(Qqq2,1.0,max(Q81z.r,max(Q81z.g,Q81z.b)));vec3 Q285=normalize(Q47p*(2.0*Qdex.z-1.0)+Qmve);float Qsmv=dot(Q285,Qa6o);float Qxsw=exp2(Qwp6.x*log2(max(sqrt(max(1.0-Qsmv*Qsmv,0.0)),1e-4)));float Qldx=1.0+Qt4d.g*Qxsw*(Qqq2-1.0);vec3 Qnma=color*Qldx;float Qd56=Q81c(Qnma);color=Qd56+mix(Qwp6.y,1.0,Qldx)*(Qnma-Qd56);
#endif
vec3 Qoa0=normalize(Q47p*(2.0*Q5kq.y-1.0)+Qmve);float Qajf=dot(Qoa0,Qa6o);float Qbpq=max(sqrt(max(1.0-Qajf*Qajf,0.0)),1e-4);vec3 Qf0g=Qt4d.a*Q7ek.rgb*exp2(Q7ek.w*log2(Qbpq))*Q2y4*(1.0-max(Q81z.r,max(Q81z.g,Q81z.b)));color+=(Q81z*Q0e2+Qf0g)*light*mix(Q5jt,1.0,Qq0u)*(0.5+0.5*Qq0u);
#endif
#if defined(Q2k2) && !defined(Qtfs)
color*=Qtm4.a;Qkq5=Qtm4.a;
#endif
#if defined(Qa2j) && !defined(Qtfs)
vec4 Q0ha=Qhxe;
#ifdef Qjrh
Q0ha=Qdx2;
#endif
vec3 Q5f6;vec3 Qfcd=vec3(viewMatrix[0][2],viewMatrix[1][2],viewMatrix[2][2]);color+=light*(0.5+0.5*Qq0u)*mix(Q5jt,1.0,Qq0u)*Quea(N,V,Quh1,Qfcd,Q0ha,Qtm4.rgb,Q5f6);
#endif
#ifdef Qih1
color*=mix(1.0,Qtm4.a,Q3od);Qkq5=mix(1.0,Qtm4.a,Q3od);
#ifdef HAS_MATCAP
vec3 Q4qm=normalize(mat3(viewMatrix)*(Qfq5*Qglo.x+Qcbo*Qglo.y+Qvfr*Qglo.z));vec2 Qbr7=Q4qm.xy*0.5+0.5;vec4 Qioc=texture2D(Qga0,vec2(Qbr7.x,1.0-Qbr7.y));vec3 Qzf5=Qioc.rgb*Q3dd.a+Qioc.a*Q3dd.rgb;color+=Qzf5*Qs9w*mix(Q5jt,1.0,Qq0u)*(0.5+0.5*Qq0u)*light;
#endif
float Qzoj=Q81c(color);float Qn9q=clamp(Qzoj-0.5,0.0,0.5);color=Qzoj+(color-Qzoj)*(Qn9q*Qn9q+1.0);
#endif
vec3 Qkp6=N;
#if defined(Qw55) || defined(Q8g4)
Qkp6=Q8m6();
#endif
vec3 Qsci=N;float Qnpn=0.0;vec4 Qff8=vec4(0.0);vec3 Qn4w=Qtm4.rgb*0.96;
#ifdef Qtfs
Qn4w=Qb4g;float Qmjc=mix(1.0,Qtm4.a,Q3od);color*=Qmjc;Qkq5=Qmjc;float Q7ao=1.0-g.a;float Qjax=clamp(dot(N,V),0.0,1.0);vec3 Qn4q;vec3 Qwz0=Quea(N,V,Quh1,Qq7n,g,Qtm4.rgb,Qn4q);float Qwoh=mix(Q5jt,1.0,Qq0u);color+=light*(0.5+0.5*Qq0u)*Qwoh*Qwz0;float Q97t=Q81c(color);float Qjsm=clamp(Q97t-0.5,0.0,0.5);color=Q97t+(color-Q97t)*(Qjsm*Qjsm+1.0);
#ifdef Qyb9
color+=texture2D(Qvhg,vUv).rgb*Qmf6*Qmjc;
#endif
#ifdef Qszw
color+=Q2wu(N,V)*Qay2*Qtm4.a*Qmjc;
#endif
vec3 Qqmw=reflect(-V,N);
#ifdef Q118
vec3 Qq0m=Qrtx(Qqmw,Q7ao);
#else
vec3 Qq0m=Qr0s(Qqmw,Q7ao,Quh1);
#endif
color+=Qq0m*Qz0g(Qn4q,Q7ao,Qjax)*clamp(Qyug,0.5,1.5)*Qeyn*Qwoh*Qrgw;
#endif
#endif
#if defined(Qpbv) && (defined(Qigr) || defined(Qq9p)) && (defined(Qw55) || defined(Q8g4) || defined(Qkjp))
float Qzrp=Q81c(color);float Quc1=clamp(Qzrp-0.5,0.0,0.5);color=Qzrp+(color-Qzrp)*(Quc1*Quc1+1.0);
#endif
#if defined(Qv8a) && defined(Qw55)
float Qerd=Qhxe.b;
#if defined(Qjrh) && !defined(Qped)
Qerd=Qdx2.b;
#endif
#ifdef Qf17
Qerd=min(Qerd,Q7f2);
#endif
color+=Qrga(N,V,Qerd);
#endif
#if defined(Q118) && defined(Qa2j) && !defined(Qtfs)
float Qipp=1.0-Q0ha.a;color+=Qrtx(reflect(-V,N),Qipp)*Qz0g(Q5f6,Qipp,clamp(dot(N,V),0.0,1.0))*clamp(Qyug,0.5,1.5)*Qeyn*mix(Q5jt,1.0,Qq0u)*Qrgw;
#endif
#if defined(Qw55) && !defined(Qtfs)
#ifdef Qyb9
color+=texture2D(Qvhg,vUv).rgb*Qmf6*mix(1.0,Qtm4.a,Q3od);
#endif
#ifdef Qszw
color+=Q2wu(N,V)*Qay2*Qtm4.a*mix(1.0,Qtm4.a,Q3od);
#endif
#endif
color=Qd77(color,N,Qsci,Qkp6,V,Qd66,Qn4w,Qnpn,Qff8.a);
#if defined(Qw55) && defined(Qvvr) && !defined(Qa2j)
float Qwhz=Qdx2.a;float Qf9h=pow(Qo18,exp2(mix(3.0,9.0,Qwhz)))*Qwhz;Qf9h=smoothstep(0.35,0.6,Qf9h)*step(0.0,Qnjh);vec3 Q68d=vec3(1.0);
#ifdef Q4f1
Q68d=texture2D(Qof2,vec2(Qo18,1.0-Qwhz)).rgb;
#endif
Q68d=mix(Q68d,Q68d*Qtm4.rgb*2.0,Qdx2.r);color+=Qf9h*Q68d*Qfuh*Qukm*Qjf5*Qbp1;
#endif
#if defined(Q8g4) && defined(Q4f1) && !defined(Qczv)
vec3 Qi5y=texture2D(Qof2,vec2(Qo18,0.5)).rgb;color+=Qi5y*Qtm4.rgb*Qukm*smoothstep(0.0,0.2,Qnjh)*Qjf5*Qbp1;
#endif
#ifdef Qco9
float Qp6z=1.0;
#if defined(Qkjp) && defined(Qigr) && defined(Qasm)
#ifdef Qacq
Qp6z=Q23y.r*mix(clamp(Qbl9()+0.5,0.0,1.0),1.0,Q23y.g);
#else
Qp6z=0.0;
#endif
#endif
color=Qq1z(color,clamp(dot(N,V),0.0,1.0),Qp6z);
#endif
color+=Qep3*Q9qv*mix(1.0,Qtm4.a,Q3od);
#ifdef Qmij
gl_FragColor=vec4(color,Qtm4.a);
#elif defined(Qcn3) && defined(ALPHA_TO_COVERAGE)
gl_FragColor=vec4(color,Q6ii);
#else
gl_FragColor=vec4(color,1.0);
#endif
#include <tonemapping_fragment>
#include <colorspace_fragment>
}
