float Q6y3=mix(1.0,faceDirection,Q9l1);
#ifdef USE_NORMALMAP_TANGENTSPACE
vec3 mapN=vec3(texture2D(normalMap,vNormalMapUv).rg*2.0-1.0,0.0);mapN.z=sqrt(max(1.0-min(dot(mapN.xy,mapN.xy),1.0),0.0))*Q6y3;mapN.xy*=normalScale;normal=normalize(tbn*mapN)*faceDirection;
#else
normal*=faceDirection*Q6y3;
#endif