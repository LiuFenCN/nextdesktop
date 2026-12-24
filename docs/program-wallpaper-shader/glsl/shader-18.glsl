
varying vec3 Q67v;void main(){vec4 Qapi=modelMatrix*vec4(position,1.0);Q67v=Qapi.xyz;gl_Position=projectionMatrix*viewMatrix*Qapi;}
