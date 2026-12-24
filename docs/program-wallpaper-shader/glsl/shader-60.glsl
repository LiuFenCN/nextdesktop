
#endif
vec3 Qwz9(vec3 Qkl5,float Qagw){vec3 N=normalize(Qpyr);vec3 Quh1=normalize(Qwtg);vec3 V=normalize(cameraPosition-Q67v);float Qphj=1.0;
#ifdef Qf17
Qphj=Q7s9(Q67v,N);
#endif
#ifdef Qsfa
vec3 Qsa1=Q11p(Qkl5);
#else
vec3 Qsa1=Qxt8(Qkl5,Qcd0)*Qg60;
#endif
Qsa1*=0.96*Q5jt;float x=clamp(dot(N,Quh1)+Qx57,-1.0,1.0);
#ifdef Qq9p
float Q5u8=max((x-0.25)*1.333333,0.0);vec4 Quhs=vec4(vec3(1.0),Q5u8*Q5u8*(3.0-2.0*Q5u8));
#else
vec4 Quhs=texture2D(Q6s8,vec2(clamp(x*0.5+0.5,0.002,0.998),0.5));
#endif
float Qq0u=min(Quhs.a,Qphj);
#ifdef Qkjp
float Qnvg=Qdc6;
#ifdef Qacq
Qnvg=Qv1s(texture2D(Qqm5,vUv));
#endif
float Q441=clamp(0.85*(1.0-clamp(dot(N,V),0.0,1.0))*Qnvg,0.0,1.0);vec3 Qb4g=Qkl5*mix(vec3(1.0),Qx3x,Q441)*0.96;float Qsk9=clamp(Qphj+Quhs.a,0.0,1.0);
#else
vec3 Qq7n=vec3(viewMatrix[0][2],viewMatrix[1][2],viewMatrix[2][2]);float Q02b=clamp((dot(N,Qq7n)-0.25)*1.333333,0.0,1.0);vec3 Qb4g=Qkl5*0.96;float Qsk9=clamp(Quhs.a+Q02b*Q02b*(3.0-2.0*Q02b)*Qphj,0.0,1.0);
#endif
float Q9vt=Q81c(0.65*Qsa1);vec3 Qb4t=mix(Q9vt+1.2*(0.65*Qsa1-Q9vt),Qsa1,Qsk9);Qb4t=mix(Qb4t,Qb4g,Qq0u);float Q5mi=max(Quhs.r,max(Quhs.g,Quhs.b))-min(Quhs.r,min(Quhs.g,Quhs.b));vec3 color=Qb4t*mix(vec3(1.0),Quhs.rgb,Q5mi);color*=clamp(Q81c(Qb4t)/max(Q81c(color),0.001),0.0,1.5);vec3 Qd66=color;
#ifdef Qkjp
vec3 Qqff=Qpg7*Qbp1;color*=mix(Qrgw,vec3(1.0),Qq0u)*Qkxp*Qyug*Qpg7+mix(vec3(Q81c(Qqff)),Qqff,Qq0u);
#else
vec3 Qqff=Qjf5*Qbp1;float Qbrb=clamp(N.y+0.15,0.0,1.0)*1.5+0.5;color*=mix(Qrgw,vec3(1.0),Qq0u)*Qbrb*Qyug*Qjf5+mix(vec3(Q81c(Qqff)),Qqff,Qq0u);
#endif
color*=Qagw;
#ifdef Qpbv
float Qfzg=Q81c(color);float Qjsm=clamp(Qfzg-0.5,0.0,0.5);color=Qfzg+(color-Qfzg)*(Qjsm*Qjsm+1.0);
#endif
Qra8=Qb4g;Q9aw=Qsa1/max(Q5jt,1e-4);Qk0u=N;Qkq5=Qagw;vec3 Qkp6=N;
#if defined(Qw55) || defined(Q8g4)
Qkp6=Q8m6();
#endif
return Qd77(color,N,N,Qkp6,V,Qd66,Qkl5*0.96,0.0,0.0);}
#endif
void main(){vec4 Qtm4=Q8gc(Q7b0(Qj7a,Q9dl,Qd76,vUv),vUv);
#if defined(Qcn3) && defined(ALPHA_TO_COVERAGE)
float Q6ii=smoothstep(Qjsh,Qjsh+max(fwidth(Qtm4.a),1e-4),Qtm4.a);if(Q6ii==0.0)discard;
#elif defined(Qcn3)
if(Qtm4.a<Qjsh)discard;
#endif
Q8z6(Q67v,vUv);
#ifdef Q26w
vec3 Q7bb=Qh16;
#else
vec3 Q7bb=Qxt8(Qtm4.rgb,Qbgh)*Qy82;
#endif
float alpha=1.0;
#ifdef Qmij
alpha=clamp(2.0*Qtm4.a,0.0,1.0);
#endif
float Qagw=mix(1.0,alpha,Q3od);
#ifdef Q3wj
gl_FragColor=vec4(Qwz9(Q7bb,Qagw),alpha);
#else
gl_FragColor=vec4(Q7bb*Qagw,alpha);
#endif
#if defined(Qcn3) && defined(ALPHA_TO_COVERAGE) && !defined(Qmij)
gl_FragColor.a=Q6ii;
#endif
#include <tonemapping_fragment>
#include <colorspace_fragment>
}
