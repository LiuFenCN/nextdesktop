
uniform float Q4fi;void main(){gl_PointSize=Q4fi;gl_Position=projectionMatrix*modelViewMatrix*vec4(position,1.0);}