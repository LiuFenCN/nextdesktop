
uniform sampler2D Qjtb;uniform sampler2D Q2bk;uniform sampler2D Qhma;uniform sampler2D Qbnl;uniform vec4 Q6ax,Qypx,Qlvc,Qhz8;uniform vec4 Q8ft,Qcyk,Q6ny,Qta9;uniform vec4 Qw01,Qo47,Qkx4,Qmxo;uniform vec4 Q7a0,Q89p,Qory,Qt56;uniform vec4 Q1bs;uniform vec4 Q4qs;uniform vec4 Qk75;uniform float Qa0h,Qde6;uniform float Qj4y,Qm03;uniform float Qcho,Qc27;uniform float Qa1a,Qst8;uniform float Q08l;uniform float Qwlx,Qvpy,Q63w,Qmyf;uniform float Q6rq,Qhdr,Qk6c,Qox8;uniform float Qwyt;void main(){vec2 Qkno=Q1ko();
#ifdef Qct5
vec4 dt=Q7z1(Qbnl,Qvcj(Q7a0,Q89p,Qory,Qt56,Qkno));vec2 dist=Q5jn(dt,Qwlx,Qvpy,Q63w,Qmyf);
#else
vec2 dist=vec2(0.0);
#endif
vec4 Qzj6=Q9q0(Q7z1(Qjtb,Qvcj(Q6ax,Qypx,Qlvc,Qhz8,Qkno)+dist*Qcho),Qc27);vec4 Qwkw=mix(vColor,vec4(1.0),Qa0h);vec4 Q4d0=Qzj6*Qwkw*Q1bs*vec4(vec3(Qj4y),Qm03);
#ifdef Qerr
Q4d0*=Q9q0(Q7z1(Q2bk,Qvcj(Q8ft,Qcyk,Q6ny,Qta9,Qkno)+dist*Qa1a),Qst8);
#endif
vec3 rgb=Q4d0.rgb;
#ifdef Qhug
vec4 b=Q7z1(Qhma,Qvcj(Qw01,Qo47,Qkx4,Qmxo,Qkno)+dist*Q08l);vec4 Qwuv=mix(vColor,vec4(1.0),Qde6)*Q4qs;rgb+=clamp(Qwuv.a*(Q4d0.a+b.a),0.0,1.0)*b.rgb*Qwuv.rgb;
#endif
float a=Q4d0.a;
#ifdef Qbet
a=clamp(a,0.0,1.0);vec3 N=normalize(Qpyr)*(gl_FrontFacing?1.0: -1.0);vec3 V=normalize(cameraPosition-Q67v);float Q425=pow(clamp(dot(V,N)+Q6rq,0.0,1.0),Qhdr);float F=mix(1.0-Q425,Q425,Qk6c);rgb=mix(rgb,Qk75.rgb,F*Qk75.a);a*=mix(1.0,F,Qox8);
#endif
a=clamp(a*Q4q8()*Qq3i(),0.0,1.0);
#ifdef Q9f0
if(a<Qwyt)discard;
#endif
Q2et(rgb,a);}
