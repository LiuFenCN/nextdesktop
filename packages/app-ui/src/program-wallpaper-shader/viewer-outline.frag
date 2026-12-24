
#include <common>
uniform sampler2D Qj7a;uniform vec3 Q9dl;uniform float Qd76;uniform float Qjsh;uniform float Qy82;uniform float Qbgh;uniform float Q3od;uniform vec3 Qh16;varying vec2 vUv;varying vec3 Q67v;

vec3 Qxt8(vec3 c,float s){float l=dot(c,vec3(0.2126,0.7152,0.0722));return max(mix(vec3(l),c,s),0.0);}vec4 Q7b0(sampler2D map,vec3 color,float opacity,vec2 uv){vec4 Qtm4=vec4(color,opacity);
#ifdef Qhc6
Qtm4*=texture2D(map,uv);
#endif
return Qtm4;}

#ifdef Qjs1
uniform vec3 Qy4q;uniform vec3 Q814;uniform vec3 Q836;
#endif
#ifdef Qeks
uniform vec3 Qkmh;uniform vec3 Qn1m;
#endif
#ifdef Quih
uniform vec3 Q0n7;
#endif
vec4 Q8gc(vec4 c,vec2 uv){
#if defined(Qjs1)
c.rgb=c.r*mix(mix(Q836,Q814,c.g),Qy4q,c.b);
#elif defined(Qeks)
c.rgb*=mix(Qn1m,Qkmh,c.a);
#elif defined(Quih)
vec2 f=fract(uv)-0.5;c.rgb*=dot(f,f)>=0.25?vec3(1.0):Q0n7;
#endif
return c;}
 
uniform float Qnv2;uniform vec3 Qtky;uniform float Qvqb;uniform float Qs6l;uniform sampler2D Quxd;uniform vec4 Qbct;uniform float Qsbt;uniform float Qp9f;uniform vec3 Q9qv;float Q8z6(vec3 Qsfn,vec2 uv){if(Qnv2<0.5)return 0.0;float d=Qvqb-dot(Qsfn,Qtky);if(Qs6l>0.0){d+=Qs6l*texture2D(Quxd,vec2(uv.x,1.0-uv.y)*Qbct.xy+Qbct.zw).r;}if(clamp(d*Qsbt,0.0,1.0)<0.01)discard;return clamp((Qp9f-d)*Qsbt,0.0,1.0);}

#ifdef Q3wj
uniform vec3 Qwtg;uniform vec3 Qjf5;uniform sampler2D Q6s8;uniform float Qg60;uniform float Qcd0;uniform vec3 Qrgw;uniform vec3 Qpg7;uniform float Qx57;uniform float Q5jt;uniform float Qbp1;uniform vec3 Qx3x;uniform float Qdc6;uniform float Qlgi;uniform sampler2D Qqm5;uniform vec2 Q0f4;varying vec3 Qpyr;

#define Q9q9 16
#if defined(Qkjp) && defined(Qigr)
#define Q93t
#endif
uniform int Qnxy;uniform vec4 Qdcf[Q9q9];uniform vec4 Qaoz[Q9q9];uniform vec4 Qt14[Q9q9];uniform vec4 Qmn5[Q9q9];uniform vec4 Q6b8[Q9q9];uniform vec3 Qsjt;
#ifdef Q8g4
uniform sampler2D Qt65;uniform float Qkud;uniform mat4 projectionMatrix;
#endif
vec3 Qra8=vec3(0.0);vec3 Q9aw=vec3(0.0);vec3 Qne3=vec3(0.0);float Q2of=1.0;float Qv75=1.0;float Qmfy=0.0;vec3 Qk0u=vec3(0.0,1.0,0.0);float Qkq5=1.0;float Qk1t=1.0;float Qbjk=1.0;float Qy2h(float x){x=clamp(x,0.0,1.0);return x*x*(3.0-2.0*x);}vec3 Q8m6(){vec3 r=Q67v-Qsjt;return normalize(vec3(r.x,0.000061,r.z));}float Qeby(vec3 N,vec3 V,vec3 Quh1,float a,float Qjax){vec3 Qt8q=normalize(Quh1+V);float Qpzu=dot(N,Qt8q);float a2=a*a;float Qtyw=Qpzu*Qpzu*(a2-1.0)+1.0;Qtyw*=Qtyw;float D=Qtyw!=a2?a2/Qtyw:1.0;return clamp(D*0.5/(2.0*Qjax+a+0.0001)-0.000061,0.0,20.0);}vec3 Qd77(vec3 Ql5y,vec3 N,vec3 Qzoy,vec3 Q0uy,vec3 V,vec3 Qc1h,vec3 Qkl5,float F,float Q108){vec3 Q03r=vec3(viewMatrix[0][2],viewMatrix[1][2],viewMatrix[2][2]);float u=1.0-abs(dot(N,V));float Qjax=clamp(dot(N,V),0.0,1.0);
#ifdef Q93t
const float Qf9u=0.5;
#else
const float Qf9u=0.25;
#endif
for(int i=0;i<Q9q9;i++){if(i>=Qnxy)break;vec4 P=Qdcf[i];vec4 D=Qt14[i];vec4 Qvps=Qmn5[i];vec4 Qtlg=Q6b8[i];vec3 Q4ho=Qaoz[i].rgb;int Qo93=int(Qaoz[i].w+0.5);vec3 Qy6d=P.xyz-Q67v;float e=D.w;if(Qo93==4){e=max(2.0*Qtlg.y,0.1);if(Qtlg.z>0.5&&Qvps.z>0.5)Qy6d=D.xyz*dot(Qy6d,D.xyz);}float Qmht=max(dot(Qy6d,Qy6d),1e-8);vec3 Quh1=Qy6d*inversesqrt(Qmht);float t=Qmht*P.w*P.w;float Qtez;if(e<0.0){float w=max(1.0-t*t,0.0);Qtez=w*w/(Qmht+1.0);}else{Qtez=pow(max(1.0-min(t,1.0),0.0),e);}if(Qvps.z>0.5){float c=clamp((dot(Quh1,-D.xyz)-Qvps.x)*Qvps.y,0.0,1.0);Qtez*=c*c;}if(Qtez<=0.0001)continue;if(Qo93==4){float Q75k=Qtlg.x*Qtez*((1.0-Qtlg.w)+Qtlg.w*Qy2h(dot(Qk0u,Quh1)+0.5));Ql5y=mix(Ql5y,Q4ho,Q75k);continue;}
#ifdef Qih1
if(Qo93==3)continue;
#endif
float Qnjh=dot(N,Quh1);float w=clamp(Qnjh,0.0,1.0);float S=clamp(dot(Q0uy,Quh1)+1.0,0.0,1.0);vec3 Qu2e=Qtez*Q4ho;vec3 diffuse=Qc1h;float Qzbp=1.0;float Qgso=Q2of;if(Qo93==0){float n=(1.0-Qtlg.y)+Qtlg.y/max(max(Qu2e.r,max(Qu2e.g,Qu2e.b))*0.75,1.0);float Qew2=Qf9u*Qtlg.x+(1.0-Qf9u*Qtlg.x)*clamp(dot(Qzoy,Quh1)+0.5,0.0,1.0);Qu2e*=n*Qew2;}else if(Qo93==1){
#ifdef Qasm
float Qs53=clamp(Qnjh+Qtlg.x,-1.0,1.0)+Qtlg.z*(1.0-Qbjk);float Qvy8=Qy2h(Qs53/(0.1+0.9*Qbjk));w=max(Qvy8*S,Qy2h(5.0*(Qtlg.w-Qk1t)));
#else
w=S*clamp(Qnjh+Qtlg.x,0.0,1.0);
#endif
diffuse=mix(Q9aw*Qtlg.y,Qra8,w);}else if(Qo93==2){diffuse=vec3(0.0);Qzbp=Qy2h(-10.0*(Qv75-Qtlg.x-0.05))*mix(1.0,Qmfy,Qtlg.z);Qgso=mix(Q2of,0.01,Qtlg.y);}if(Qo93!=3){vec3 Qkpo=vec3(0.0);
#if defined(Q8g4) && defined(Qczv)
Qkpo=Q8fx(normalize(Quh1+V))*Q0e2;
#else
Qkpo=Qeby(N,V,Quh1,Qgso,Qjax)*Qne3*Qzbp;
#endif
Ql5y+=Qu2e*(diffuse*Qkq5+w*Qkpo*Qvps.w);}else{vec3 Qjcw=cross(Q03r,cross(Q03r,Quh1));float Qdjw=length(Qjcw);float Q2kq=Qdjw>1e-5?clamp(dot(N,-Qjcw/Qdjw),0.0,1.0):0.0;float Qi5y=Qy2h((u-(0.8-0.6*Qtlg.x))/(0.1+0.2*Qtlg.x));
#ifdef Q93t
float Q441=mix(Qi5y*F,F*Q108,clamp(10.0*Qtlg.x-3.0,0.0,1.0))*S;
#else
float Q441=Qi5y*S;
#ifdef Q8g4
if(Qkud>0.5&&Qkud<1.5){
#ifdef Q3wj
vec2 Q12p=gl_FragCoord.xy/Q0f4;float Q25h=isOrthographic?abs((gl_FragCoord.z*2.0-1.0-projectionMatrix[3][2])/projectionMatrix[2][2]):1.0/gl_FragCoord.w;
#else
vec4 Qy55=viewMatrix*vec4(Q67v,1.0);vec4 Qlyy=projectionMatrix*Qy55;vec2 Q12p=Qlyy.xy/Qlyy.w*0.5+0.5;float Q25h=abs(Qy55.z);
#endif
vec2 Qhya=(mat3(viewMatrix)*N).xy;Qhya*=inversesqrt(max(dot(Qhya,Qhya),1e-8));vec2 Qmet=vec2(textureSize(Qt65,0));Qhya.x*=Qmet.y/Qmet.x;vec2 Qo7t=Q12p+Qhya*Qtlg.x*0.006;Qo7t=clamp(Qo7t,1.0/Qmet,1.0-1.0/Qmet);float Qfrl=texture2D(Qt65,Qo7t).x*2.0-1.0;float Qd72=isOrthographic?(Qfrl-projectionMatrix[3][2])/projectionMatrix[2][2]:projectionMatrix[3][2]/(Qfrl+projectionMatrix[2][2]);Q441=Qy2h((abs(Qd72)-Q25h-0.1)*10.0)*S;}
#endif
#endif
Ql5y+=Qtez*Q441*Q4ho*Q2kq*(0.5+Qtlg.y*(Qkl5-0.5))*Qkq5;}}return Ql5y;}

#ifdef Qf17

uniform sampler2DShadow Qdk3;uniform mat4 Qkbm;uniform vec3 Qbz7;uniform vec2 Q5tw;uniform vec4 Qjd8;void Qrg1(float offset,out vec3 a,out vec3 b){float Qx2b=(offset+0.5)*(offset+0.5)*0.5;float Qt5i=min(offset,0.0);float Qfkw=max(offset,0.0);float Q89b=1.0-offset;float Qf11=1.0+offset;a=0.16*vec3(Qx2b-offset,Q89b,Q89b-Qt5i*Qt5i+1.0);b=0.16*vec3(Qf11-Qfkw*Qfkw+1.0,Qf11,Qx2b);}float Q7s9(vec3 P,vec3 N){vec3 Quh1=Qbz7;float Q75k=1.0-clamp(-dot(N,Quh1),0.0,0.9);vec3 Q44q=P+Quh1*(Q5tw.x*Q75k)+N*(Q5tw.y*Q75k);vec3 c=(Qkbm*vec4(Q44q,1.0)).xyz;if(c.x<=0.0||c.y<=0.0||c.x>=1.0||c.y>=1.0||c.z>=1.0)return 1.0;float z=max(c.z,0.0);vec2 t=c.xy*Qjd8.zw;vec2 Qn9u=floor(t+0.5);vec2 Quue=t-Qn9u;vec3 Qryd,Qz5z,Qrov,Q4cw;Qrg1(Quue.x,Qryd,Qz5z);Qrg1(Quue.y,Qrov,Q4cw);vec3 Qovg=vec3(Qryd.x+Qryd.y,Qryd.z+Qz5z.x,Qz5z.y+Qz5z.z);vec3 Qyxb=vec3(Qrov.x+Qrov.y,Qrov.z+Q4cw.x,Q4cw.y+Q4cw.z);vec3 Qfiz=(vec3(Qryd.y,Qz5z.x,Qz5z.z)/Qovg+vec3(-2.5,-0.5,1.5))*Qjd8.x;vec3 Qd4a=(vec3(Qrov.y,Q4cw.x,Q4cw.z)/Qyxb+vec3(-2.5,-0.5,1.5))*Qjd8.y;vec2 Qhue=Qn9u*Qjd8.xy;float s=0.0;s+=Qovg.x*Qyxb.x*texture(Qdk3,vec3(Qhue+vec2(Qfiz.x,Qd4a.x),z));s+=Qovg.y*Qyxb.x*texture(Qdk3,vec3(Qhue+vec2(Qfiz.y,Qd4a.x),z));s+=Qovg.z*Qyxb.x*texture(Qdk3,vec3(Qhue+vec2(Qfiz.z,Qd4a.x),z));s+=Qovg.x*Qyxb.y*texture(Qdk3,vec3(Qhue+vec2(Qfiz.x,Qd4a.y),z));s+=Qovg.y*Qyxb.y*texture(Qdk3,vec3(Qhue+vec2(Qfiz.y,Qd4a.y),z));s+=Qovg.z*Qyxb.y*texture(Qdk3,vec3(Qhue+vec2(Qfiz.z,Qd4a.y),z));s+=Qovg.x*Qyxb.z*texture(Qdk3,vec3(Qhue+vec2(Qfiz.x,Qd4a.z),z));s+=Qovg.y*Qyxb.z*texture(Qdk3,vec3(Qhue+vec2(Qfiz.y,Qd4a.z),z));s+=Qovg.z*Qyxb.z*texture(Qdk3,vec3(Qhue+vec2(Qfiz.z,Qd4a.z),z));return s;}

#endif

uniform sampler2D Qqej;uniform float Qfcs;vec3 Q24d(vec3 c){c=clamp(c,0.0,1.0);return mix(c*12.92,1.055*pow(c,vec3(1.0/2.4))-0.055,step(0.0031308,c));}vec3 Qf6v(vec3 c){return mix(c/12.92,pow((c+0.055)/1.055,vec3(2.4)),step(0.04045,c));}vec3 Q11p(vec3 Qf1u){float n=Qfcs;vec3 c=Q24d(Qf1u)*(n-1.0);float Qzqo=floor(c.b);float Q6fr=min(Qzqo+1.0,n-1.0);float v=1.0-(c.g+0.5)/n;vec3 Qwc7=texture2D(Qqej,vec2((Qzqo*n+c.r+0.5)/(n*n),v)).rgb;vec3 Q25w=texture2D(Qqej,vec2((Q6fr*n+c.r+0.5)/(n*n),v)).rgb;return Qf6v(mix(Qwc7,Q25w,c.b-Qzqo));}const float Qkxp= 0.725;const float Qyug= 0.2877;float Q81c(vec3 c){return dot(c,vec3(0.212673,0.715152,0.072175));}

#ifdef Qacq
uniform vec3 Qwsf;uniform vec3 Q5cn;

float Qbl9(){vec3 Qu75=vec3(viewMatrix[0][2],viewMatrix[1][2],viewMatrix[2][2]);vec2 Q7su=vec2(dot(Qu75,Q5cn),dot(Qu75,Qwsf));return Q7su.y/max(length(Q7su),1e-4);}float Qv1s(vec4 Q23y){float Qmqd=mix(clamp(Qbl9()+0.5,0.0,1.0),1.0,Q23y.g);return mix(Qlgi,Qdc6,Q23y.b)*Q23y.r*Qmqd;}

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
