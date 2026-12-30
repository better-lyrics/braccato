// SDR fallback for hosts without WebGPU video textures. Each pass draws into a
// small texture. Only presentation runs at canvas resolution.
import {
	type BackgroundOptions,
	GlBackground,
	Pass,
	type Source,
	backgroundSettings,
	glUniforms,
	loopsOver,
} from "./background.js";

const vertex = `#version 300 es
out vec2 uv;
void main(){
    uv = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2);
    gl_Position = vec4(uv * 2. - 1., 0., 1.);
}`;
const header = `#version 300 es
precision highp float;
precision highp int;
in vec2 uv;
out vec4 color;
uniform sampler2D picture, aux;
uniform vec4 p;
vec3 decode(vec3 c) {
    return mix(pow((c + .055) / 1.055, vec3(2.4)), c / 12.92, lessThanEqual(c,vec3(.04045)));
}
vec3 encode(vec3 c) {
    return mix(1.055 * pow(c,vec3(1./2.4)) - .055, c * 12.92, lessThanEqual(c,vec3(.0031308)));
}
`;

const capture = `
void main(){
    vec2 a = p.yz * .25, b = vec2(a.x,-a.y);
    vec2 at = vec2(uv.x,1.-uv.y);
    vec3 c = (decode(texture(picture,at+a).rgb) + decode(texture(picture,at-a).rgb)
            + decode(texture(picture,at+b).rgb) + decode(texture(picture,at-b).rgb)) * .25;
    color = vec4(encode(mix(decode(texture(aux,uv).rgb),c,p.x)),1.);
}`;

// A single fragment finds the 90th percentile. Keep both ends of the
// transition on the GPU so the output can interpolate without a readback.
const analyze = `
void main(){
    int levels[64];
    for(int i=0;i<64;i++) levels[i]=0;
    int n=int(p.x);
    for(int y=0;y<n;y++) for(int x=0;x<n;x++){
        vec3 c=textureLod(picture,(vec2(x,y)+.5)/p.x,0.).rgb;
        float light=dot(c,vec3(.2126,.7152,.0722));
        levels[int(round(clamp(light,0.,1.)*63.))]++;
    }
    int count=0, level=0;
    for(int i=0;i<64;i++){
        count+=levels[i];
        level=i;
        if(count>int(.9*p.x*p.x)) break;
    }
    float gain=min(1.,(1.-.8*p.y)*63./max(1.,float(level)));
    vec2 old=texelFetch(aux,ivec2(0),0).rg;
    color=vec4(p.w>0. ? mix(old.x,old.y,p.z) : gain,gain,0.,1.);
}`;

// Share the separable blur weights with the WebGPU implementation.
const tint = `
void main(){
    int stride=int(p.x);
    ivec2 start=ivec2(gl_FragCoord.xy)*stride;
    vec3 sum=vec3(0.);
    for(int y=0;y<stride;y++) for(int x=0;x<stride;x++){
        ivec2 at=start+ivec2(x,y);
        vec3 c=textureLod(picture,(vec2(at)+.5)/128.,0.).rgb;
        float dark=1.-smoothstep(0.,.5,dot(c,vec3(.299,.587,.114)));
        sum+=mix(c,vec3(.157,.157,.235),dark*.15)
            *texelFetch(aux,ivec2(at.x,0),0).r*texelFetch(aux,ivec2(at.y,0),0).r;
    }
    color=vec4(sum,1.);
}`;
const blur = `
void main(){
    ivec2 at=ivec2(gl_FragCoord.xy), axis=ivec2(p.xy);
    int row=axis.x==1 ? at.x : at.y;
    ivec2 start=at+axis*(int(texelFetch(aux,ivec2(0,row),0).r)-row);
    vec3 sum=vec3(0.);
    for(int i=1;i<textureSize(aux,0).x;i++)
        sum+=texelFetch(picture,start+axis*(i-1),0).rgb*texelFetch(aux,ivec2(i,row),0).r;
    color=vec4(sum,1.);
}`;

// Same simplex displacement as background.wgsl, sampled on a 40x40 grid.
const displace = `
vec3 permute(vec3 x){return mod((x*34.+1.)*x,289.);}
float noise2d(vec2 v){
    const vec4 c=vec4(.211324865405187,.366025403784439,-.577350269189626,.024390243902439);
    vec2 cell=floor(v+dot(v,c.yy));
    vec2 a=v-cell+dot(cell,c.xx);
    vec2 s=a.x>a.y ? vec2(1,0) : vec2(0,1);
    vec2 b=a+c.xx-s, d=a+c.zz, i=mod(cell,289.);
    vec3 k=permute(permute(i.y+vec3(0.,s.y,1.))+i.x+vec3(0.,s.x,1.));
    vec3 m=max(.5-vec3(dot(a,a),dot(b,b),dot(d,d)),0.);
    vec3 x=2.*fract(k*c.www)-1., h=abs(x)-.5, u=x-floor(x+.5);
    vec3 weights=m*m*m*m*(1.79284291400159-.85373472095314*(u*u+h*h));
    return 130.*dot(weights,u*vec3(a.x,b.x,d.x)+h*vec3(a.y,b.y,d.y));
}
void main(){
    vec2 at=(gl_FragCoord.xy-.5)/39.;
    float t=p.x*.05;
    vec2 large=vec2(noise2d(at*.35+vec2(t,t*.7)),noise2d(at*.35+vec2(-t*.8,t*.5)+50.));
    vec2 small=vec2(noise2d(at*.9+vec2(t*1.2,-t)+vec2(100,0)),noise2d(at*.9+vec2(-t,t*1.1)+vec2(0,100)));
    color=vec4(.5+.5*mix(large,small,.35),0.,1.);
}`;
const output = `
uniform sampler2D lighting;
uniform vec4 light;
void main(){
    vec2 center=uv-.5;
    vec2 scene=center/light.w;
    vec2 shift=texture(aux,((scene+.5)*39.+.5)/40.).rg*2.-1.;
    vec2 warped=scene+shift*p.y*(1.-smoothstep(0.,.7,length(scene)));
    vec3 c=texture(picture,warped*light.z+.5).rgb*(1.-dot(center,center)*.3);
    float gray=dot(c,vec3(.299,.587,.114));
    vec3 r=fract(vec3(floor(gl_FragCoord.xy),floor(p.x*60.))*.1031);
    vec3 q=r+dot(r,r.zyx+31.32);
    float grain=(fract((q.x+q.y)*q.z)-.5)*p.w;
    vec2 dim=texelFetch(lighting,ivec2(0),0).rg;
    vec3 rgb=clamp(mix(vec3(gray),c,p.z)+grain,0.,1.)*mix(dim.x,dim.y,light.x);
    color=vec4(encode(decode(rgb)*light.y),1.);
}`;

export function createWebGLBackground(
	canvas: HTMLCanvasElement,
	{ settings, overrides, beat, onError }: BackgroundOptions = {},
) {
	const context = canvas.getContext("webgl2", { alpha: false, antialias: false, depth: false });
	if (!context) throw Error("WebGL2 unavailable");
	const gl = context;
	const doc = canvas.ownerDocument;
	const win = doc.defaultView!;
	const reduced = win.matchMedia("(prefers-reduced-motion: reduce)");

	const resources: (() => void)[] = [];
	function texture(filter: GLenum = gl.LINEAR) {
		const tex = gl.createTexture();
		resources.push(() => gl.deleteTexture(tex));
		gl.bindTexture(gl.TEXTURE_2D, tex);
		gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, filter);
		gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, filter);
		gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
		gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
		return tex;
	}
	function weights() {
		const tex = texture(gl.NEAREST);
		return (width: number, height: number, data: Float32Array) => {
			gl.bindTexture(gl.TEXTURE_2D, tex);
			gl.texImage2D(gl.TEXTURE_2D, 0, gl.R32F, width, height, 0, gl.RED, gl.FLOAT, data);
			return tex;
		};
	}
	function target() {
		const tex = texture();
		const fb = gl.createFramebuffer();
		resources.push(() => gl.deleteFramebuffer(fb));
		gl.bindFramebuffer(gl.FRAMEBUFFER, fb);
		gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, tex, 0);
		return {
			tex,
			fb,
			width: 0,
			height: 0,
			resize(width: number, height = width) {
				if (this.width === width && this.height === height) return;
				this.width = width;
				this.height = height;
				gl.bindTexture(gl.TEXTURE_2D, tex);
				gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, width, height, 0, gl.RGBA, gl.UNSIGNED_BYTE, null);
			},
		};
	}
	function bind(unit: number, tex: WebGLTexture | null) {
		gl.activeTexture(gl.TEXTURE0 + unit);
		gl.bindTexture(gl.TEXTURE_2D, tex);
	}
	function pass(fragment: string) {
		const program = gl.createProgram();
		resources.push(() => gl.deleteProgram(program));
		for (const [kind, code] of [
			[gl.VERTEX_SHADER, vertex],
			[gl.FRAGMENT_SHADER, header + fragment],
		] as const) {
			const shader = gl.createShader(kind)!;
			gl.shaderSource(shader, code);
			gl.compileShader(shader);
			gl.attachShader(program, shader);
			gl.deleteShader(shader);
		}
		gl.linkProgram(program);
		if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
			throw Error(
				[gl.getProgramInfoLog(program), ...gl.getAttachedShaders(program)!.map((s) => gl.getShaderInfoLog(s))].join(
					"\n",
				),
			);
		}
		gl.useProgram(program);
		gl.uniform1i(gl.getUniformLocation(program, "aux"), 1);
		gl.uniform1i(gl.getUniformLocation(program, "lighting"), 2);
		const p = gl.getUniformLocation(program, "p");
		const light = gl.getUniformLocation(program, "light");
		return (
			out: ReturnType<typeof target> | null,
			picture: WebGLTexture,
			aux: WebGLTexture | null,
			x = 0,
			y = 0,
			z = 0,
			w = 0,
			dim?: WebGLTexture,
			params?: Float32Array,
		) => {
			gl.useProgram(program);
			gl.bindFramebuffer(gl.FRAMEBUFFER, out?.fb ?? null);
			gl.viewport(0, 0, out?.width ?? canvas.width, out?.height ?? canvas.height);
			bind(0, picture);
			bind(1, aux);
			gl.uniform4f(p, x, y, z, w);
			if (light && dim && params) {
				bind(2, dim);
				gl.uniform4fv(light, params, 4, 4);
			}
			gl.drawArrays(gl.TRIANGLES, 0, 3);
		};
	}

	const upload = texture();
	const share = weights();
	const rows = weights();
	const maps = [target(), target()];
	const dims = [target(), target()];
	const tinted = target();
	const across = target();
	const blurred = target();
	const shifts = target();
	for (const t of dims) t.resize(1);
	shifts.resize(40);
	const programs = (() => {
		try {
			return [capture, analyze, tint, blur, displace, output].map(pass);
		} catch (error) {
			for (const free of resources) free();
			throw error;
		}
	})();
	const [sample, measure, color, gather, bend, paint] = programs;
	const state = new GlBackground();
	const offset = state.uniforms();
	let params: Float32Array | undefined;
	let config: ReturnType<typeof backgroundSettings>;
	const { width, height } = backgroundSettings(settings, true, overrides);
	for (const t of maps) t.resize(width, height);
	let asked: [Source | null, HTMLMediaElement | null] = [null, null];
	let looping = false;
	let source: Source | null = null;
	let playback: HTMLMediaElement | null = null;
	let video: HTMLVideoElement | null = null;
	let columns: WebGLTexture;
	let kernel: WebGLTexture;
	let raf = 0;
	let disposed = false;
	let position: number | undefined;
	let frame: number | undefined;
	let ready = false;
	function watchFrame() {
		if (
			video &&
			typeof video.requestVideoFrameCallback === "function" &&
			!doc.hidden &&
			!reduced.matches &&
			!playback?.paused &&
			!playback?.ended
		) {
			frame = video.requestVideoFrameCallback(() => {
				frame = undefined;
				ready = true;
				schedule();
			});
		}
	}
	function stopFrame() {
		if (frame !== undefined) video?.cancelVideoFrameCallback(frame);
		frame = undefined;
		ready = false;
	}
	const driver = {
		kernel(cells: number, size: number, data: Float32Array) {
			columns = share(128, 1, data.subarray(2, 130));
			kernel = rows(data[1] + 1, size, data.subarray(130));
			tinted.resize(cells);
			across.resize(size, cells);
			blurred.resize(size);
		},
	};
	function render(plan: number, p: Float32Array) {
		const i = plan & Pass.MapOne ? 1 : 0;
		const d = plan & Pass.DimOne ? 1 : 0;
		if (plan & Pass.Capture) {
			if (plan & Pass.Upload) {
				bind(0, upload);
				gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, source!);
				position = video?.currentTime;
				ready = false;
				if (frame === undefined) watchFrame();
			}
			const map = maps[i];
			sample(map, upload, maps[1 - i].tex, p[8], 1 / map.width, 1 / map.height);
		}
		if (plan & (Pass.Capture | Pass.Kernel)) {
			color(tinted, maps[i].tex, columns, p[9]);
			gather(across, tinted.tex, kernel, 1, 0);
			gather(blurred, across.tex, kernel, 0, 1);
		}
		if (plan & Pass.Analyze) measure(dims[d], maps[i].tex, dims[1 - d].tex, config.grid, config.strength, p[10], p[11]);
		if (plan & Pass.Warp) bend(shifts, upload, null, p[0]);
		paint(null, blurred.tex, shifts.tex, p[0], p[1], p[2], p[3], dims[d].tex, p);
	}
	function schedule() {
		if (!disposed && source && !raf && !doc.hidden) raf = win.requestAnimationFrame(draw);
	}
	function draw(now: number) {
		raf = 0;
		if (disposed || !source || doc.hidden) return;
		const unread = !!video && (video.readyState < 2 || video.seeking || !video.videoWidth);
		try {
			const moving = !reduced.matches && !playback?.paused && !playback?.ended;
			if (!state.due(now, unread)) return schedule();
			const poll = !!video && !video.requestVideoFrameCallback;
			const beatValue = moving && config.reactive && beat ? beat(now) || 0 : undefined;
			const plan = state.draw(
				now,
				moving,
				reduced.matches,
				poll ? position !== video?.currentTime : ready,
				poll,
				typeof beatValue === "object" ? beatValue.speed || 0 : beatValue,
				typeof beatValue === "object" ? beatValue.zoom || 0 : undefined,
				unread,
			);
			if (!(plan & Pass.Present)) return;
			if (plan & Pass.Kernel) state.configure(driver);
			params = glUniforms(offset, params);
			render(plan, params);
			opacity(plan & Pass.Fading ? state.opacity() : config.opacity);
			if (plan & Pass.Again) schedule();
		} catch (error) {
			fail(error);
		}
	}
	let visibleOpacity: number | undefined;
	function opacity(value: number) {
		if (visibleOpacity === value) return;
		visibleOpacity = value;
		canvas.style.opacity = String(value);
		canvas.toggleAttribute("data-opaque", value === 1);
	}
	function catchUp() {
		if (video && position !== video.currentTime) state.catch_up();
	}
	function wake({ type }: Event) {
		stopFrame();
		state.wake(type === "loadeddata" || (type === "seeked" && looping));
		if (type === "emptied") state.fade(config.transition);
		else if (type === "seeking" && video) looping = loopsOver(video, position ?? -1);
		else if (type === "seeked") {
			if (!looping) state.fade(config.response);
		} else if (type !== "loadeddata" && type !== "play" && type !== "playing") catchUp();
		watchFrame();
		schedule();
	}
	function listen(method: "addEventListener" | "removeEventListener") {
		for (const event of ["playing", "play", "pause", "ended"]) playback?.[method](event, wake);
		if (video)
			for (const event of ["loadeddata", "seeking", "seeked", "emptied", "playing"]) video[method](event, wake);
	}
	function setSource(
		next: Source | null,
		player: HTMLMediaElement | null = next?.tagName === "VIDEO" ? (next as HTMLVideoElement) : null,
	) {
		if (disposed) return;
		asked = [next, player];
		if (source === next && player === playback) return;
		stopFrame();
		listen("removeEventListener");
		playback = player;
		state.wake(false);
		if (source !== next) {
			source = next;
			video = next?.tagName === "VIDEO" ? (next as HTMLVideoElement) : null;
			config = backgroundSettings(settings, !!video, overrides);
			if (!source || !config.enabled) {
				source = null;
				video = null;
				state.clear();
				opacity(0);
				return;
			}
			looping = false;
			state.source(config, !!video);
		} else catchUp();
		listen("addEventListener");
		watchFrame();
		schedule();
	}
	function setOverrides(next: BackgroundOptions["overrides"]) {
		if (disposed) return;
		overrides = next;
		const [again, player] = asked;
		if (!source) return setSource(again, player);
		config = backgroundSettings(settings, !!video, overrides);
		if (!config.enabled) {
			setSource(null);
			asked = [again, player];
			return;
		}
		state.change(config);
		if (!raf) state.wake(false);
		schedule();
	}
	function destroy() {
		if (disposed) return;
		disposed = true;
		win.cancelAnimationFrame(raf);
		stopFrame();
		listen("removeEventListener");
		doc.removeEventListener("visibilitychange", wake);
		reduced.removeEventListener("change", wake);
		canvas.removeEventListener("webglcontextlost", fail);
		state.free();
		gl.useProgram(null);
		for (const free of resources) free();
		opacity(0);
	}
	function fail(error: unknown) {
		destroy();
		onError?.(error);
	}
	opacity(0);
	doc.addEventListener("visibilitychange", wake);
	reduced.addEventListener("change", wake);
	canvas.addEventListener("webglcontextlost", fail);
	return { setSource, setOverrides, destroy, resize: schedule };
}
