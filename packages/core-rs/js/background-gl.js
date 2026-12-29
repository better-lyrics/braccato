// SDR fallback for hosts without WebGPU video textures. Each pass draws into a
// small texture. Only presentation runs at canvas resolution.
import {
	LONGEST_STEP_MS,
	backgroundMotion,
	backgroundSettings,
	blurKernel,
	cosine,
	loopsOver,
	mixLook,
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
    // The finished picture zooms under a vignette that stays.
    vec2 center=uv-.5, near=center/light.w;
    vec2 shift=texture(aux,((near+.5)*39.+.5)/40.).rg*2.-1.;
    vec2 warped=near+shift*p.y*(1.-smoothstep(0.,.7,length(near)));
    vec3 c=texture(picture,warped*light.z+.5).rgb*(1.-dot(center,center)*.3);
    float gray=dot(c,vec3(.299,.587,.114));
    vec3 r=fract(vec3(floor(gl_FragCoord.xy),floor(p.x*60.))*.1031);
    vec3 q=r+dot(r,r.zyx+31.32);
    float grain=(fract((q.x+q.y)*q.z)-.5)*p.w;
    vec2 dim=texelFetch(lighting,ivec2(0),0).rg;
    vec3 rgb=clamp(mix(vec3(gray),c,p.z)+grain,0.,1.)*mix(dim.x,dim.y,light.x);
    color=vec4(encode(decode(rgb)*light.y),1.);
}`;

export function createWebGLBackground(canvas, { settings, overrides, beat, onError } = {}) {
	const gl = canvas.getContext("webgl2", { alpha: false, antialias: false, depth: false });
	if (!gl) throw Error("WebGL2 unavailable");
	const doc = canvas.ownerDocument;
	const win = doc.defaultView;
	const reduced = win.matchMedia("(prefers-reduced-motion: reduce)");
	const motion = backgroundMotion(beat);
	const resources = [];
	function texture(filter = gl.LINEAR) {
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
		return (width, height, data) => {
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
			resize(width, height = width) {
				if (this.width === width && this.height === height) return;
				this.width = width;
				this.height = height;
				gl.bindTexture(gl.TEXTURE_2D, tex);
				gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, width, height, 0, gl.RGBA, gl.UNSIGNED_BYTE, null);
			},
		};
	}
	function bind(unit, tex) {
		gl.activeTexture(gl.TEXTURE0 + unit);
		gl.bindTexture(gl.TEXTURE_2D, tex);
	}
	function pass(fragment) {
		const program = gl.createProgram();
		resources.push(() => gl.deleteProgram(program));
		for (const [kind, code] of [
			[gl.VERTEX_SHADER, vertex],
			[gl.FRAGMENT_SHADER, header + fragment],
		]) {
			const shader = gl.createShader(kind);
			gl.shaderSource(shader, code);
			gl.compileShader(shader);
			gl.attachShader(program, shader);
			gl.deleteShader(shader);
		}
		gl.linkProgram(program);
		if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
			throw Error(
				[gl.getProgramInfoLog(program), ...gl.getAttachedShaders(program).map((s) => gl.getShaderInfoLog(s))].join(
					"\n",
				),
			);
		}
		gl.useProgram(program);
		gl.uniform1i(gl.getUniformLocation(program, "aux"), 1);
		gl.uniform1i(gl.getUniformLocation(program, "lighting"), 2);
		const p = gl.getUniformLocation(program, "p");
		const light = gl.getUniformLocation(program, "light");
		return (out, picture, aux, x = 0, y = 0, z = 0, w = 0) => {
			gl.useProgram(program);
			gl.bindFramebuffer(gl.FRAMEBUFFER, out?.fb ?? null);
			gl.viewport(0, 0, out?.width ?? canvas.width, out?.height ?? canvas.height);
			bind(0, picture);
			bind(1, aux);
			gl.uniform4f(p, x, y, z, w);
			if (light) {
				bind(2, dim.tex);
				gl.uniform4f(light, dimmed(last), look.brightness, scale, 1 + motion.zoom * look.beatZoom);
			}
			gl.drawArrays(gl.TRIANGLES, 0, 3);
		};
	}

	const upload = texture();
	const share = weights();
	const rows = weights();
	let map = target();
	let previous = target();
	let dim = target();
	let oldDim = target();
	const tinted = target();
	const across = target();
	const blurred = target();
	const shifts = target();
	dim.resize(1);
	oldDim.resize(1);
	shifts.resize(40);
	let sample;
	let measure;
	let color;
	let gather;
	let bend;
	let paint;
	try {
		[sample, measure, color, gather, bend, paint] = [capture, analyze, tint, blur, displace, output].map(pass);
	} catch (error) {
		for (const free of resources) free();
		throw error;
	}

	let config;
	const { width, height } = backgroundSettings(settings, true, overrides);
	for (const t of [map, previous]) t.resize(width, height);
	let source;
	/** What the host asked for, also while the settings turn it off. */
	let asked = [null, null];
	let playback;
	let video;
	let columns;
	let kernel;
	let stride;
	let scale;
	let passes;
	let raf = 0;
	let disposed = false;
	let dirty = false;
	let haveMap = false;
	let last;
	let position;
	let frame;
	let ready = false;
	let looping = false;
	const paused = () => !!(playback?.paused || playback?.ended);
	const unread = () => video && (source.readyState < 2 || source.seeking || !source.videoWidth);
	function watchFrame() {
		if (video && source.requestVideoFrameCallback && !doc.hidden && !reduced.matches && !paused()) {
			frame = source.requestVideoFrameCallback(() => {
				frame = undefined;
				ready = true;
				schedule();
			});
		}
	}
	function stopFrame() {
		if (frame !== undefined) source.cancelVideoFrameCallback(frame);
		frame = undefined;
		ready = false;
	}
	let imported;
	let uploaded;
	let measured;
	let dims = false;
	// What is on screen stays in `previous` while the next picture fades in over it.
	let transition;
	let cut = true;
	let look;
	let lookBefore;
	/** The next picture has yet to come, so what is on screen is in `previous`, not in `map`. */
	const waiting = () => transition && transition.time === undefined;
	/** Never sooner than a fade that is under way. */
	function fade(least) {
		const ms = Math.max(least, transition ? transition.ms - (transition.time ?? 0) : 0);
		dirty = true;
		if (!haveMap || !ms) {
			transition = undefined;
			cut = true;
			return;
		}
		if (!waiting()) {
			[map, previous] = [previous, map];
			lookBefore = look;
		}
		transition = { ms, amount: 0 };
	}
	/** Goes on to the frame that the video is on, which nothing else tells about while it is paused. */
	function catchUp() {
		if (!video || !source || position === source.currentTime) return;
		if (transition) dirty = true;
		else fade(config.response);
	}
	/** How far the dimming is on its way to the last brightness found. */
	const dimmed = (now) => (config.dimMs ? Math.min(1, (now - measured) / config.dimMs) : 1);
	function configureBlur() {
		if (look.passes === passes) return;
		passes = look.passes;
		const { cells, size, data } = blurKernel(passes);
		stride = 128 / cells;
		scale = (128 * (size - 1)) / (127 * size);
		columns = share(128, 1, data.subarray(2, 130));
		kernel = rows(data[1] + 1, size, data.subarray(130));
		tinted.resize(cells);
		across.resize(size, cells);
		blurred.resize(size);
	}
	function soften() {
		configureBlur();
		color(tinted, (waiting() ? previous : map).tex, columns, stride);
		gather(across, tinted.tex, kernel, 1, 0);
		gather(blurred, across.tex, kernel, 0, 1);
	}
	function update(now, fresh) {
		if (fresh) {
			bind(0, upload);
			gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, source);
			position = source.currentTime;
			uploaded = now;
			ready = false;
			if (frame === undefined) watchFrame();
		}
		let amount = 1;
		const slowest = Math.min(
			config.drawRate || Number.POSITIVE_INFINITY,
			(video && config.rate) || Number.POSITIVE_INFINITY,
		);
		const elapsed = Math.min(now - imported, Math.max(LONGEST_STEP_MS, 1500 / slowest));
		if (transition) {
			transition.time = waiting() ? 0 : transition.time + elapsed;
			const progress = Math.min(1, transition.time / transition.ms);
			amount = transition.amount = cosine(progress);
			look = mixLook(lookBefore, config, amount);
			if (progress === 1) transition = undefined;
		} else {
			look = config;
			if (!cut && video && config.response) amount = 1 - Math.exp(-elapsed / config.response);
			[map, previous] = [previous, map];
		}
		sample(map, upload, previous.tex, amount, 1 / map.width, 1 / map.height);
		imported = now;
		haveMap = true;
		dirty = cut = false;
		soften();
		if (
			measured === undefined ||
			((config.strength || dims) && (now - measured >= config.interval || ((!video || paused()) && !transition)))
		) {
			[dim, oldDim] = [oldDim, dim];
			const known = measured !== undefined;
			measure(dim, map.tex, oldDim.tex, config.grid, config.strength, known ? dimmed(now) : 1, Number(known));
			measured = now;
			dims = config.strength > 0;
		}
	}
	function schedule() {
		if (!disposed && source && !raf && !doc.hidden) raf = win.requestAnimationFrame(draw);
	}
	function draw(now) {
		raf = 0;
		// Until a video has a frame, the picture before it stays and moves on.
		if (disposed || !source || doc.hidden || (unread() && !haveMap)) return;
		try {
			const moving = !reduced.matches && !paused();
			const dt = last === undefined ? 0 : now - last;
			if (!(dirty && !unread()) && last !== undefined && config.drawRate && dt + 0.5 < 1000 / config.drawRate)
				return schedule();
			last = now;
			const speed = motion.advance(config, now, Math.min(dt, 100), moving, reduced.matches);
			const fresh =
				!unread() &&
				(dirty ||
					(video &&
						moving &&
						(source.requestVideoFrameCallback ? ready : position !== source.currentTime) &&
						(!config.rate || now - uploaded + 0.5 >= 1000 / config.rate)));
			if (fresh || (transition && !waiting())) update(now, fresh);
			if (look.warp) bend(shifts, upload, null, motion.clock);
			paint(null, blurred.tex, shifts.tex, motion.clock, look.warp, look.saturation, look.dither);
			if (look.opacity !== visible) opacity(look.opacity);
			if (
				(transition && !waiting()) ||
				dimmed(now) < 1 ||
				(moving && video && (ready || !source.requestVideoFrameCallback)) ||
				(((moving && config.speed) || speed) && (config.warp || config.dither)) ||
				(config.beatZoom && ((moving && config.reactive && beat) || motion.zoom))
			)
				schedule();
		} catch (error) {
			fail(error);
		}
	}
	let visible;
	function opacity(value) {
		visible = value;
		canvas.style.opacity = String(value);
		canvas.toggleAttribute("data-opaque", value === 1);
	}
	function wake({ type }) {
		stopFrame();
		if (type === "emptied") fade(config.transition);
		else if (type === "seeking") looping = loopsOver(source, position);
		else if (type === "seeked") {
			if (looping) dirty = true;
			else fade(config.response);
		} else if (type === "loadeddata") dirty = true;
		else if (type !== "playing" && type !== "play") catchUp();
		watchFrame();
		last = undefined;
		schedule();
	}
	function listen(method) {
		for (const event of ["playing", "play", "pause", "ended"]) playback?.[method](event, wake);
		if (video)
			for (const event of ["loadeddata", "seeking", "seeked", "emptied", "playing"]) source[method](event, wake);
	}
	function setSource(next, player = next?.tagName === "VIDEO" ? next : null) {
		if (disposed) return;
		asked = [next, player];
		if (source === next && player === playback) return;
		stopFrame();
		listen("removeEventListener");
		playback = player;
		last = undefined;
		if (source !== next) {
			source = next;
			video = source?.tagName === "VIDEO";
			config = backgroundSettings(settings, video, overrides);
			if (!source || !config.enabled) {
				source = null;
				haveMap = video = false;
				measured = transition = undefined;
				opacity(0);
				return;
			}
			fade(config.transition);
		} else catchUp();
		listen("addEventListener");
		watchFrame();
		schedule();
	}
	/** Takes other overrides without a new canvas. Only the size of the samples stays. */
	function setOverrides(next) {
		if (disposed) return;
		overrides = next;
		const [again, player] = asked;
		if (!source) return setSource(again, player);
		config = backgroundSettings(settings, video, overrides);
		if (!config.enabled) {
			setSource(null);
			asked = [again, player];
			return;
		}
		if (haveMap && !cut) {
			look = transition ? mixLook(lookBefore, config, transition.amount) : config;
			soften();
		}
		dirty = true;
		if (!raf) last = undefined;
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
		gl.useProgram(null);
		for (const free of resources) free();
		opacity(0);
	}
	function fail(error) {
		destroy();
		onError?.(error);
	}
	opacity(0);
	doc.addEventListener("visibilitychange", wake);
	reduced.addEventListener("change", wake);
	canvas.addEventListener("webglcontextlost", fail);
	return { setSource, setOverrides, destroy, resize: schedule };
}
