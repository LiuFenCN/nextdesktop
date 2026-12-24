
vec3 Qxt8(vec3 c,float s){float l=dot(c,vec3(0.2126,0.7152,0.0722));return max(mix(vec3(l),c,s),0.0);}vec4 Q7b0(sampler2D map,vec3 color,float opacity,vec2 uv){vec4 Qtm4=vec4(color,opacity);
#ifdef Qhc6
Qtm4*=texture2D(map,uv);
#endif
return Qtm4;}
