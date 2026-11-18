const POINTS = {
  in: 72,
  ft: 864,
  yd: 2592,
  mi: 4561920,
  mm: 72 / 25.4,
  cm: 720 / 25.4,
  m: 72000 / 25.4,
  km: 72000000 / 25.4,
  pt: 1,
  pc: 12,
  tpt: 72 / 72.27,
  tpc: 864 / 72.27,
  ci: 12.7872,
};

const NAMES = {
  inch: "in",
  inches: "in",
  foot: "ft",
  feet: "ft",
  yard: "yd",
  yards: "yd",
  mile: "mi",
  miles: "mi",
  millimeter: "mm",
  millimeters: "mm",
  centimeter: "cm",
  centimeters: "cm",
  meter: "m",
  meters: "m",
  kilometer: "km",
  kilometers: "km",
  point: "pt",
  points: "pt",
  pica: "pc",
  picas: "pc",
  traditional_point: "tpt",
  traditional_points: "tpt",
  traditional_pica: "tpc",
  traditional_picas: "tpc",
  cicero: "ci",
  ciceros: "ci",
  pixel: "px",
  pixels: "px",
  percent: "%",
};

const unitOf = (name) => {
  const key = String(name ?? "").trim().toLowerCase().replace(/\s+/g, "_");
  if (key in POINTS || key === "px" || key === "%") return key;
  return NAMES[key] ?? "?";
};

export function UnitValue(value, unit) {
  if (!(this instanceof UnitValue)) return new UnitValue(value, unit);
  if (value instanceof UnitValue) {
    this.value = value.value;
    this.type = unit === undefined ? value.type : unitOf(unit);
  } else if (unit === undefined && typeof value === "string") {
    const match = /^\s*([-+]?(?:\d+\.?\d*|\.\d+)(?:e[-+]?\d+)?)\s*(.*?)\s*$/i.exec(value);
    this.value = match ? Number(match[1]) : 0;
    this.type = match ? unitOf(match[2]) : "?";
  } else {
    this.value = Number(value);
    this.type = unitOf(unit);
  }
  this.baseUnit = null;
}

const pointsPer = (unitValue, type) => {
  if (type in POINTS) return POINTS[type];
  const base = unitValue.baseUnit ?? UnitValue.baseUnit;
  if (type === "px") return base.as("pt");
  if (type === "%") return base.as("pt") / 100;
  return NaN;
};

UnitValue.baseUnit = new UnitValue(1 / 72, "in");

UnitValue.prototype.as = function (unit) {
  const type = unitOf(unit);
  if (type === "?" || this.type === "?") throw new Error(`UnitValue cannot convert ${this.type} to ${unit}`);
  if (type === this.type) return this.value;
  return (this.value * pointsPer(this, this.type)) / pointsPer(this, type);
};

UnitValue.prototype.convert = function (unit) {
  const type = unitOf(unit);
  if (type === "?" || this.type === "?") return false;
  this.value = this.as(type);
  this.type = type;
  return true;
};

UnitValue.prototype.toString = function () {
  return `${this.value} ${this.type}`;
};

UnitValue.prototype.valueOf = function () {
  return this.value;
};
