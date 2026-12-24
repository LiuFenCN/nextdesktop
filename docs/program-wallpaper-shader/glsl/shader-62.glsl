
uniform sampler2D Qjtb;uniform vec4 Qdq1;uniform float Qj4y,Qm03,Qc27;uniform float Qw81;uniform vec4 Qe8k;uniform float Qjud,Q00a,Q3lu;uniform float Qql9;varying vec2 vUv;varying float Qh9b;void main(){vec4 c=Qdq1*vec4(vec3(Qj4y),Qm03);vec4 t=texture2D(Qjtb,vUv);t=mix(t,vec4(1.0,1.0,1.0,t.r),Qc27);vec4 Qc7p=c*t;float z=abs(Qh9b);float Qzee=Qw81!=0.0?clamp((z-Qe8k.x)/(Qe8k.y-Qe8k.x),0.0,1.0)*clamp((z-Qe8k.z)/(Qe8k.w-Qe8k.z),0.0,1.0):1.0;float a=clamp(Qzee*Qc7p.a,0.0,1.0);if(a<Qjud)discard;vec3 rgb=clamp(max(Qc7p.rgb-Q00a,0.0)*Q3lu+Qc7p.rgb,0.0,1000.0);gl_FragColor=vec4(rgb*Qql9,a);
#include <colorspace_fragment>
}
