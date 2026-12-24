
#ifdef Q2v7
attribute vec4 tangent;varying vec4 Qrog;
#endif
#ifdef Qxsr
attribute vec4 Q8pf;
#endif
attribute vec4 Qu2s;vec4 Q9ef(vec4 Q094,vec4 Qo0c){vec4 m=floor(Q094*255.0+0.5);vec4 Q44q=floor(Qo0c*255.0+0.5);return floor((m+1.0)*Q44q/256.0)/255.0;}float Qe4h(float Q1by,float size){float Q8nw=(isOrthographic?1.0:Q1by)*2.0/projectionMatrix[0][0];return clamp(size,Qxfi*Q8nw,Ql6x*Q8nw);}void main(){vec3 Qn9u=(modelMatrix*vec4(Qqe4,1.0)).xyz;vec3 Qfkw=vec3(viewMatrix[0][0],viewMatrix[1][0],viewMatrix[2][0]);vec3 up=vec3(viewMatrix[0][1],viewMatrix[1][1],viewMatrix[2][1]);vec3 Qci9=vec3(viewMatrix[0][2],viewMatrix[1][2],viewMatrix[2][2]);vec3 Qapi;vec3 Qc84;vec2 Q59w;vec4 Qbzo=Qwh9;
#if defined(Qj08)
float depth=max(-(viewMatrix*vec4(Qn9u,1.0)).z,1e-4);vec2 size=vec2(Qe4h(depth,Q49b.x),Qe4h(depth,Q49b.y));vec2 c=(position.xy-Qujc.xy)*size;float s=sin(Q49b.z);float Q75k=cos(Q49b.z);c=vec2(c.x*Q75k+c.y*s,-c.x*s+c.y*Q75k);Qapi=Qn9u+(Qfkw*c.x+up*c.y)*Qd5q-Qci9*Qujc.z*size.x;Qc84=Qci9;Q59w=uv;
#elif defined(Qxrs)
vec3 Qkh6=(viewMatrix*vec4(Qn9u,1.0)).xyz;vec3 Qv3a=(viewMatrix*vec4(Qd5q,0.0)).xyz;vec2 size=Q49b.xy;vec3 Qi7k=Qpee;float Qzwv=max(max(size.x,size.y),1e-6);float Qfox=size.x*Qe4h(max(-Qkh6.z,1e-4),Qzwv)/Qzwv;float Q10d=dot(Qv3a,Qv3a);vec3 Qdfa=Qkh6;vec3 Qjam=Qkh6;vec2 Qovf=vec2(1.0,0.0);if(Q10d>1e-10){float Qh0q=inversesqrt(Q10d);Qdfa=Qkh6+Qv3a*(Qh0q*2.0*Qujc.y*Qi7k.y*size.y);Qjam=Qdfa-Qv3a*(Qs55+Qh0q*Qmo8*Qi7k.x*size.y);Qovf=vec2(Qdfa.z*Qjam.y-Qdfa.y*Qjam.z,Qdfa.x*Qjam.z-Qdfa.z*Qjam.x);float Qzrf=length(Qovf);Qovf=Qzrf>1e-10?Qovf/Qzrf:vec2(1.0,0.0);}vec3 Qota=vec3(Qovf,0.0)*Qfox;vec3 Q44q=mix(Qdfa,Qjam,position.x+0.5)+Qota*(position.y+Qujc.x*Qi7k.x);Qapi=(inverse(viewMatrix)*vec4(Q44q,1.0)).xyz;Qc84=Qci9;Q59w=vec2(position.x+0.5,position.y+0.5);
#elif defined(Qxsr)
Qapi=(modelMatrix*vec4(position,1.0)).xyz;Qc84=Qci9;Q59w=uv;
#elif defined(Qemi)
float depth=max(-(viewMatrix*vec4(Qn9u,1.0)).z,1e-4);float Q5dn=max(length(Q49b),1e-10);float Qq4t=max(length(Qd5q),1e-10);vec3 Q2ee=Q49b*(Qe4h(depth,Q5dn)/Q5dn);vec3 Qdjg=Qd5q*(Qe4h(depth,Qq4t)/Qq4t);vec3 Qfq6=position-Qujc;Qapi=Qn9u+Q2ee*Qfq6.x+Qdjg*Qfq6.y+Qpee*Qfq6.z;Qc84=normalize(cross(Q49b,Qd5q));Q59w=uv;
#else
vec3 Qfq6=position-Qujc;Qapi=Qn9u+Q49b*Qfq6.x+Qd5q*Qfq6.y+Qpee*Qfq6.z;Qc84=normalize(mat3(Q49b,Qd5q,Qpee)*normal);
#ifdef Q2v7
float Qlje=dot(cross(Q49b,Qd5q),Qpee)<0.0? -1.0:1.0;Qrog=vec4(normalize(mat3(Q49b,Qd5q,Qpee)*tangent.xyz),tangent.w*Qlje);
#endif
Q59w=vec2(uv.x,1.0-uv.y);Qbzo=Q9ef(Qu2s,Qwh9);
#endif
#ifdef Qxsr
vUv=Q59w;Qcfa=vec2(0.0);Qnqy=vec4(0.0);vColor=Q8pf;
#else
vUv=Qcqg.xy+Q59w*Qcqg.zw;
#ifdef Qgzv
Qcfa=vUv;
#else
Qcfa=vec2(0.0);
#endif
Qnqy=Q6rf;vColor=Qbzo;
#endif
vec3 Qsb4=cameraPosition-Qapi;float d=length(Qsb4);Qapi+=Qsb4/max(d,1e-6)*(min(max(d-1.0,0.0),Q5z3)+0.001);Q67v=Qapi;Qpyr=Qc84;gl_Position=projectionMatrix*viewMatrix*vec4(Qapi,1.0);
