
#ifndef Qsj5
{const vec3 Qbfc=vec3(0.272229,0.674082,0.053689);vec3 Qudd=gl_FragColor.rgb;vec3 Qc1c=max(vec3(dot(vec3(0.613192,0.339512,0.047366),Qudd),dot(vec3(0.070206,0.916336,0.013450),Qudd),dot(vec3(0.020619,0.109568,0.869606),Qudd)),0.0);float Qkle=clamp(dot(Qbfc,Qc1c)/0.3,0.0,1.0);Qc1c*=1.0-0.105*(1.0-Qkle*Qkle*(3.0-2.0*Qkle));float Q8uz=dot(Qbfc,Qc1c);Qc1c=max(Q8uz+ 