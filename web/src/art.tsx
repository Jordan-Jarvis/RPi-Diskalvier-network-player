import { useId } from "react";

export function Emblem({ size = 24 }: { size?: number }) {
  return (
    <svg
      aria-hidden="true"
      width={size}
      height={size}
      viewBox="0 0 32 32"
      fill="none"
    >
      <path d="M6 6h20v20H6z" stroke="currentColor" strokeWidth="1.5" />
      <path
        d="M11 6v20m5-20v20m5-20v20"
        stroke="currentColor"
        strokeWidth="1.2"
      />
      <path d="M10 6h3v12h-3zm5 0h3v12h-3zm5 0h3v12h-3z" fill="currentColor" />
    </svg>
  );
}

export function HeroArt() {
  const id = useId();
  return (
    <svg
      className="hero-art"
      viewBox="0 0 610 390"
      preserveAspectRatio="xMidYMid slice"
      aria-hidden="true"
    >
      <defs>
        <linearGradient id={`${id}rim`} x1="0" x2="1" y1="0" y2="1">
          <stop stopColor="#e6c1a3" />
          <stop offset=".47" stopColor="#9c6051" />
          <stop offset="1" stopColor="#2d1924" />
        </linearGradient>
        <linearGradient id={`${id}body`} x1="0" x2="1" y1="0" y2="1">
          <stop stopColor="#79514d" />
          <stop offset=".55" stopColor="#422630" />
          <stop offset="1" stopColor="#1e1621" />
        </linearGradient>
        <linearGradient id={`${id}key`} x1="0" x2="0" y1="0" y2="1">
          <stop stopColor="#eee1c9" />
          <stop offset="1" stopColor="#ba917f" />
        </linearGradient>
        <pattern
          id={`${id}grid`}
          width="22"
          height="22"
          patternUnits="userSpaceOnUse"
        >
          <path
            d="M22 0H0v22"
            fill="none"
            stroke="#edd4c6"
            strokeWidth=".45"
            opacity=".24"
          />
        </pattern>
        <filter id={`${id}shadow`} x="-30%" y="-30%" width="165%" height="180%">
          <feDropShadow
            dx="10"
            dy="15"
            stdDeviation="11"
            floodColor="#21131a"
            floodOpacity=".65"
          />
        </filter>
      </defs>
      <path d="M0 0h610v390H0z" fill={`url(#${id}grid)`} opacity=".65" />
      {[120, 145, 173, 207, 244].map((r) => (
        <circle
          key={r}
          cx="333"
          cy="178"
          r={r}
          fill="none"
          stroke="#ecc9b2"
          strokeWidth=".8"
          opacity=".23"
        />
      ))}
      <circle cx="333" cy="178" r="151" fill="#dba689" opacity=".14" />
      <path
        d="M333 13v330M155 178h356M467 53v30m-15-15h30M219 306v24m-12-12h24"
        stroke="#f8d8c1"
        opacity=".52"
        strokeWidth=".8"
      />
      <g
        transform="translate(150 2) rotate(-18 170 165) scale(1.03)"
        filter={`url(#${id}shadow)`}
      >
        <path
          d="M41 248V114c0-44 24-69 62-69 44 0 58 42 123 51 62 8 92 43 92 100v52Z"
          fill={`url(#${id}body)`}
          stroke="#be8972"
          strokeWidth="3"
        />
        <path
          d="M53 236V114c0-37 19-57 50-57 35 0 55 41 121 50 54 8 82 38 82 89v40Z"
          fill="none"
          stroke={`url(#${id}rim)`}
          strokeWidth="2"
        />
        <path
          d="M66 211V120c0-26 14-48 38-48 28 0 53 40 120 48 42 6 69 33 69 77v14Z"
          fill="#bd875f"
          stroke="#c89475"
          strokeWidth="2"
        />
        <path
          d="M82 202V127c0-21 8-35 26-35 19 0 46 38 119 46 35 4 53 23 53 59v5Z"
          fill="#8a5346"
        />
        {Array.from({ length: 31 }, (_, i) => (
          <path
            key={i}
            d={`M${74 + i * 6.8} 210L${85 + i * 5.97} ${i < 7 ? 98 + i * 0.9 : 102 + (i - 7) * 4.12}`}
            stroke={i % 4 === 0 ? "#f0c681" : "#db9f6d"}
            strokeWidth={i % 4 === 0 ? "1.4" : ".8"}
            opacity=".84"
          />
        ))}
        <path
          d="M64 205h231v20H64z"
          fill="#372229"
          stroke="#d7a78b"
          strokeWidth="1.4"
        />
        <path
          d="M38 224h284v75H38z"
          fill="#2d1d28"
          stroke="#c08a72"
          strokeWidth="2"
        />
        {Array.from({ length: 23 }, (_, i) => (
          <rect
            key={i}
            x={52 + i * 11.1}
            y="231"
            width="10.45"
            height="56"
            rx="1.5"
            fill={`url(#${id}key)`}
          />
        ))}
        {Array.from(
          { length: 22 },
          (_, i) =>
            ![2, 6].includes(i % 7) && (
              <rect
                key={i}
                x={59.5 + i * 11.1}
                y="228"
                width="7.2"
                height="34"
                rx="1.4"
                fill="#30212b"
                stroke="#5b3c3b"
                strokeWidth=".8"
              />
            ),
        )}
        <path
          d="M38 291h284m-275 5h265"
          fill="none"
          stroke="#a26e62"
          strokeWidth=".8"
        />
      </g>
      <path d="M481 344h47m-47 6h30" stroke="#e7c9ba" opacity=".58" />
    </svg>
  );
}

export function Sleeve({
  name,
  small = false,
  variant,
}: {
  name: string;
  small?: boolean;
  variant?: number;
}) {
  const id = useId();
  const index =
    variant ??
    { Chopin: 0, Bach: 1, "Disklavier Jazz I": 2, "Classical I": 3 }[name] ??
    Array.from(name).reduce((acc, ch) => acc + ch.charCodeAt(0), 0) % 4;
  const colors = [
    ["#785957", "#d4a797", "#f6dbce"],
    ["#3d4d3b", "#738768", "#d9dac1"],
    ["#60495d", "#99738d", "#edcdde"],
    ["#87613f", "#c28f60", "#f3d3a0"],
  ][index % 4];
  return (
    <div
      className={`sleeve ${small ? "sleeve-small" : ""}`}
      style={{ backgroundColor: colors[0] }}
      aria-hidden="true"
    >
      <svg
        viewBox="0 0 240 175"
        preserveAspectRatio="xMidYMid slice"
        fill="none"
      >
        <defs>
          <radialGradient id={`${id}fill`}>
            <stop stopColor={colors[1]} />
            <stop offset="1" stopColor={colors[0]} />
          </radialGradient>
          <pattern
            id={`${id}lines`}
            width="5"
            height="5"
            patternUnits="userSpaceOnUse"
          >
            <path
              d="M0 1h5"
              stroke={colors[2]}
              opacity=".12"
              strokeWidth=".6"
            />
          </pattern>
        </defs>
        <path d="M0 0h240v175H0z" fill={`url(#${id}fill)`} />
        <path d="M0 0h240v175H0z" fill={`url(#${id}lines)`} />
        {index % 4 === 0 && (
          <g stroke={colors[2]} strokeWidth=".75" opacity=".8">
            {Array.from({ length: 13 }, (_, i) => (
              <ellipse
                key={i}
                cx="120"
                cy="87"
                rx={65 - i * 3.25}
                ry={17 + i * 2}
                transform={`rotate(${i * 13} 120 87)`}
              />
            ))}
            <circle cx="120" cy="87" r="5" fill={colors[2]} />
          </g>
        )}
        {index % 4 === 1 && (
          <g stroke={colors[2]} strokeWidth=".8" opacity=".79">
            {Array.from({ length: 9 }, (_, i) => (
              <path
                key={i}
                d={`M${45 + i * 5} 155V87a${75 - i * 5} ${55 - i * 4} 0 0 1 ${150 - i * 10} 0v68`}
              />
            ))}
            <path d="M120 20v135m-85-43h170" opacity=".6" />
          </g>
        )}
        {index % 4 === 2 && (
          <g stroke={colors[2]} strokeWidth=".8" opacity=".82">
            {Array.from({ length: 17 }, (_, i) => (
              <circle
                key={i}
                cx={92 + i * 3.4}
                cy={80 + Math.sin(i * 0.33) * 23}
                r={31 + i * 1.25}
              />
            ))}
            <path d="M27 141h186M27 31h186" opacity=".55" />
          </g>
        )}
        {index % 4 === 3 && (
          <g stroke={colors[2]} strokeWidth=".8" opacity=".85">
            {Array.from({ length: 16 }, (_, i) => (
              <path
                key={i}
                d={`M${37 + i * 3} ${117 + i * 1.5}L${100 + i * 1.7} ${37 + i * 2.6}L${200 - i * 2.6} ${94 + i * 3}Z`}
              />
            ))}
          </g>
        )}
        <path
          d="M13 13h20m-20 0v14m214 135h-20m20 0v-14"
          stroke={colors[2]}
          opacity=".75"
          strokeWidth=".75"
        />
      </svg>
    </div>
  );
}
