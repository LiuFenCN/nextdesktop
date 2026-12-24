
#ifdef Qco9
uniform vec3 Q0qz;uniform vec4 Qdh0;uniform vec3 Qmil;uniform float Qtoe;vec3 Qq1z(vec3 c,float Qf66,float Qezt){float Qfzg=Q81c(c);c=(mix(vec3(Qfzg),c,Q0qz.x)-0.5)*Q0qz.y+0.5;c=mix(c*Q0qz.z,Qdh0.rgb,Qdh0.a);float w=Qtoe;float t=clamp((w-Qf66)/w,0.0,1.0);return c+t*t*(3.0-2.0*t)*Qezt*Qmil;}
#endif
float Qocf(vec3 Quh1){float f=dot(Quh1,Qwsf);float s=dot(Quh1,Q5cn);float Qke3=length(vec2(f,s));float Qg9i=Qke3<1e-4?0.0:acos(clamp(f/Qke3,-1.0,1.0))/PI;vec2 uv=s<0.0?vUv:vec2(1.0-vUv.x,vUv.y);float Qgwa=texture2D(Qgmp,uv).b;return smoothstep(Qg9i- 