#ifdef USE_EMISSIVEMAP
vec4 Q5sl=texture2D(emissiveMap,vEmissiveMapUv);totalEmissiveRadiance=Q5sl.r*totalEmissiveRadiance+Q5sl.g*Q55u+Q5sl.b*Q477+Q5sl.a*Qmhi;
#endif
totalEmissiveRadiance*=mix(diffuseColor.rgb,vec3(1.0),Q11v);