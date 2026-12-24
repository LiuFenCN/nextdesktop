
void main(){float t=clamp((Q98r.x+Q98r.y-distance(Q67v,Q8wz))/Q98r.y,0.0,1.0);float Qzee=t*t*(3.0-2.0*t);if(Qzee<=0.0)discard;float v=clamp(0.95-Q7s9(Q67v,vec3(0.0,1.0,0.0)),0.0,1.0)*Qzl6.a*Qzee;gl_FragColor=vec4(mix(vec3(1.0),Qzl6.rgb,v),1.0);
#include <colorspace_fragment>
gl_FragColor.a=mix(1.0,1.0-gl_FragColor.r,Qxk6);}
