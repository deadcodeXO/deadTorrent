import { useEffect, useState } from "react";
import { CircleMarker, MapContainer, TileLayer, Tooltip, useMap } from "react-leaflet";
import "leaflet/dist/leaflet.css";

export type GeoPeer = { ip: string; city: string; region?: string; country: string; latitude: number; longitude: number; client?: string };
type PositionedPeer = { peer: GeoPeer; position: [number, number] };

function ConnectedPeerDots({ peers, accent }: { peers: GeoPeer[]; accent: string }) {
  const map = useMap();
  const [dots, setDots] = useState<PositionedPeer[]>([]);

  useEffect(() => {
    const update = () => {
      const groups = new Map<string, GeoPeer[]>();
      for (const peer of peers) {
        const key = `${peer.latitude.toFixed(4)},${peer.longitude.toFixed(4)}`;
        groups.set(key, [...(groups.get(key) ?? []), peer]);
      }
      const next: PositionedPeer[] = [];
      for (const group of groups.values()) {
        const center = map.latLngToLayerPoint([group[0].latitude, group[0].longitude]);
        group.forEach((peer, index) => {
          if (group.length === 1) {
            next.push({ peer, position: [peer.latitude, peer.longitude] });
            return;
          }
          const ring = 9 + Math.min(8, group.length * 1.25);
          const angle = -Math.PI / 2 + (index / group.length) * Math.PI * 2;
          const point = center.add([Math.cos(angle) * ring, Math.sin(angle) * ring]);
          const separated = map.layerPointToLatLng(point);
          next.push({ peer, position: [separated.lat, separated.lng] });
        });
      }
      setDots(next);
    };
    update();
    map.on("zoomend moveend", update);
    return () => { map.off("zoomend moveend", update); };
  }, [map, peers]);

  return <>{dots.map(({ peer, position }) => <CircleMarker key={peer.ip} center={position} radius={3.5} pathOptions={{ color: "var(--panel)", weight: 1, fillColor: accent, fillOpacity: 0.96 }}><Tooltip direction="top" opacity={0.98}><strong>Connected peer</strong><br/>{[peer.city, peer.region, peer.country].filter(Boolean).join(", ")}<br/>Approximate IP-network location<br/>{peer.ip}{peer.client ? <><br/>{peer.client}</> : null}</Tooltip></CircleMarker>)}</>;
}

export default function ConnectionMap({ peers, emptyMessage }: { peers: GeoPeer[]; emptyMessage: string }) {
  const accent = getComputedStyle(document.documentElement).getPropertyValue("--accent").trim() || "#6ea8fe";
  return <div className="geo-map-shell"><MapContainer className="geo-map" center={[0, 0]} zoom={0} minZoom={0} maxZoom={8} scrollWheelZoom zoomControl attributionControl>
    <TileLayer attribution='&copy; <a href="https://www.openstreetmap.org/copyright">OpenStreetMap contributors</a>' url="https://tile.openstreetmap.org/{z}/{x}/{y}.png" />
    <ConnectedPeerDots peers={peers} accent={accent}/>
  </MapContainer>{peers.length===0&&<div className="map-empty-overlay"><span className="map-empty-dot"/><span>{emptyMessage}</span></div>}</div>;
}
