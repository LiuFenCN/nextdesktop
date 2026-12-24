
#include <common>
uniform float Qof7;uniform vec3 Q3yz;uniform sampler2D Qm7u,Q956,Qqh3,Q1mr;uniform vec4 Qgc2,Q9dl,Qay2,Qjdw;uniform float Qdbs,Qqrc,Qkd3;uniform float Q3p6,Q1de,Qg9h;uniform float Qut1,Qrh7,Q9da,Qazn,Qucy;uniform float Qne0,Q6s0,Qmt0,Qvg8,Qmk8;varying vec2 vUv;varying vec3 Q67v;varying vec3 Qpyr;
#ifdef Q2v7
varying vec4 Qrog;
#endif
vec4 Q7z1(sampler2D t,vec2 uv){return texture2D(t,vec2(uv.x,1.0-uv.y));}void main(){vec2 Qo7u=vUv;vec2 uv1=vUv;vec4 Qtm4=Q7z1(Qm7u,Qo7u*Qgc2.xy+Qgc2.zw);vec3 Qkl5=mix(clamp(Qtm4.rgb*Q9dl.rgb*Qdbs,0.0,1.0),Q9dl.rgb,Qqrc);vec3 N=normalize(Qpyr);
#ifdef Q2v7
vec3 T=normalize(Qrog.xyz);vec3 B= -(Qrog.w>0.0?1.0: -1.0)*cross(T,N);
#else
vec3 T=normalize(cross(abs(N.y)<0.99?vec3(0.0,1.0,0.0):vec3(1.0,0.0,0.0),N));vec3 B=cross(N,T);
#endif
vec3 Q6je=N*(gl_FrontFacing?1.0:(Qkd3>0.0? -1.0:1.0));vec3 V=normalize(cameraPosition-Q67v);float Qayb=Qtm4.a*Q9dl.a;float m=Q3p6!=0.0?Qayb+Q3p6*(Q7z1(Q1mr,uv1).r-Qayb):mix(Qtm4.a,1.0,clamp(Q1de-1.0,0.0,1.0))*(1.0-Qg9h);vec3 Qifz=vec3(0.0);if(m>0.01){vec3 Qtw5=normalize(vec3(dot(T,V),dot(B,V),dot(N,V)));vec2 Qhue=Qtw5.xy/(Qtw5.z+0.42)/max(Qtw5.z,0.001)* -Qut1;vec2 Qt6f=mix(Qo7u,uv1,Qucy);float n=min(Qrh7,20.0);float Qs1w=1.0/n;vec2 Qovf=Qhue*Qs1w;vec2 Qj7h=Qovf;vec2 Qnpw=vec2(0.0);float Qij1=1.0-Qs1w;float Qso9=1.0;float Q473=0.0;float Qfqn=0.0;bool Qs40=false;for(int Q75k=1;Q75k<=21;Q75k++){if(float(Q75k)>=n+1.0)break;float s=Q7z1(Qqh3,Qt6f*Qazn+Qj7h).r;if(Qij1<s){Qfqn=s;Qs40=true;break;}Qnpw=Qj7h;Q473=s;Qso9=Qij1;Qij1-=Qs1w;Qj7h+=Qovf;}if(!Qs40)Qfqn=Q473;float w=(Q473-Qso9)/(Q473-Qfqn+Qij1-Qso9);vec2 offset=Qovf*w+Qnpw;float Q44q=Q7z1(Q956,(Qt6f+offset)*Q9da).r;vec3 c=mix(Qjdw.rgb,Qay2.rgb,Q44q);float Q425=pow(max(clamp(dot(V,Q6je),0.0,1.0),0.001),floor(Qvg8))*m*m;float Q7vk=1.0-Qmt0;float b=0.5*(Q7vk*cos(Qof7*Qne0*0.05+(Q3yz.x+Q3yz.y+Q3yz.z)*Q6s0)+1.0+Qmt0);Qifz=clamp(b*Q425*c,0.0,1000.0)*Qmk8;}vec3 Quh1=normalize(V+vec3(0.0,0.6,0.0));vec3 rgb=Qkl5*(0.25+0.75*max(dot(Q6je,Quh1),0.0))+Qifz;gl_FragColor=vec4(clamp(rgb,0.0,1000.0),1.0);
#include <tonemapping_fragment>
#include <colorspace_fragment>
}
