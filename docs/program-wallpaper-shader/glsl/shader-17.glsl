
uniform sampler2D Qj7a;uniform float Qd76;uniform float Qjsh;varying vec2 vUv;
#ifdef Qubg
uniform sampler2D Qobx;varying vec2 Qjbn;
#endif
void main(){
#ifdef Qcn3
if(texture2D(Qj7a,vUv).a*Qd76<Qjsh)discard;
#endif
#ifdef Qubg
if(texture2D(Qobx,Qjbn).a*Qd76<Qjsh)discard;
#endif
gl_FragColor=vec4(1.0);}
