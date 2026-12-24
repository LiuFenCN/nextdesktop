
float Qbl9(){vec3 Qu75=vec3(viewMatrix[0][2],viewMatrix[1][2],viewMatrix[2][2]);vec2 Q7su=vec2(dot(Qu75,Q5cn),dot(Qu75,Qwsf));return Q7su.y/max(length(Q7su),1e-4);}float Qv1s(vec4 Q23y){float Qmqd=mix(clamp(Qbl9()+0.5,0.0,1.0),1.0,Q23y.g);return mix(Qlgi,Qdc6,Q23y.b)*Q23y.r*Qmqd;}
