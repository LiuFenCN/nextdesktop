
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
