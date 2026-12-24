
varying vec3 worldPosition;void main(){vec4 Qapi=modelMatrix*vec4(position,1.0);worldPosition=Qapi.xyz;gl_Position=projectionMatrix*viewMatrix*Qapi;}