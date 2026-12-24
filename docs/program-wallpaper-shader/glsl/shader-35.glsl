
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
