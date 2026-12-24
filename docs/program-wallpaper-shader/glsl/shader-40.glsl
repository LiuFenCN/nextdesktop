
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
