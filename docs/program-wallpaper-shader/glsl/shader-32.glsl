
uniform float Qtsk;float Q9k3(vec3 N,float a){if(Qtsk==0.0)return a;vec3 Qz35=dFdx(N);vec3 Qzb2=dFdy(N);float variance=0.15*(dot(Qz35,Qz35)+dot(Qzb2,Qzb2));float Qge1=min(2.0*variance,0.2);return sqrt(min(a*a+Qge1,1.0));}
