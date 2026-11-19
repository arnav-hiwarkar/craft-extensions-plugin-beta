const PAIRS = [
  ["Mk  ", "make"],
  ["Dlt ", "delete"],
  ["Dplc", "duplicate"],
  ["slct", "select"],
  ["setd", "set"],
  ["getd", "get"],
  ["Hd  ", "hide"],
  ["Shw ", "show"],
  ["move", "move"],
  ["Cls ", "close"],
  ["GsnB", "gaussianBlur"],
  ["Invr", "invert"],
  ["Invs", "inverse"],
  ["FltI", "flattenImage"],
  ["MrgV", "mergeVisible"],
  ["capp", "application"],
  ["Dcmn", "document"],
  ["Lyr ", "layer"],
  ["Chnl", "channel"],
  ["HstS", "historyState"],
  ["Prpr", "property"],
  ["null", "null"],
  ["T   ", "to"],
  ["Nw  ", "new"],
  ["Usng", "using"],
  ["Nm  ", "name"],
  ["Rds ", "radius"],
  ["Opct", "opacity"],
  ["Vsbl", "visible"],
  ["fsel", "selection"],
  ["Rctn", "rectangle"],
  ["Top ", "top"],
  ["Left", "left"],
  ["Btom", "bottom"],
  ["Rght", "right"],
  ["Ofst", "offset"],
  ["Hrzn", "horizontal"],
  ["Vrtc", "vertical"],
  ["Wdth", "width"],
  ["Hght", "height"],
  ["Rslt", "resolution"],
  ["LyrI", "layerID"],
  ["DocI", "documentID"],
  ["Ttl ", "title"],
  ["Svng", "saving"],
  ["YsN ", "yesNo"],
  ["N   ", "no"],
  ["Ys  ", "yes"],
  ["Ordn", "ordinal"],
  ["Trgt", "targetEnum"],
  ["Al  ", "allEnum"],
  ["None", "none"],
  ["#Pxl", "pixelsUnit"],
  ["#Prc", "percentUnit"],
  ["#Rsl", "densityUnit"],
  ["Cnt ", "count"],
  ["ItmI", "itemIndex"],
];

const FIRST_DYNAMIC = 3000;
const byString = new Map();
const byId = new Map();
const charOf = new Map();
let next = FIRST_DYNAMIC;

const pack = (code) => {
  const text = String(code);
  if (text.length !== 4) throw new RangeError(`a charID is four characters, not ${JSON.stringify(text)}`);
  return [...text].reduce((id, ch) => id * 256 + (ch.charCodeAt(0) & 0xff), 0);
};

const unpack = (id) => String.fromCharCode((id >>> 24) & 0xff, (id >>> 16) & 0xff, (id >>> 8) & 0xff, id & 0xff);

for (const [char, string] of PAIRS) {
  const id = pack(char);
  byString.set(string, id);
  byId.set(id, string);
  charOf.set(id, char);
}

export const charIDToTypeID = (code) => pack(code);

export const stringIDToTypeID = (name) => {
  const key = String(name);
  if (!byString.has(key)) {
    byString.set(key, next);
    byId.set(next, key);
    next++;
  }
  return byString.get(key);
};

export const typeIDToStringID = (id) => byId.get(id) ?? (id >= 0x20202020 ? unpack(id) : "");

export const typeIDToCharID = (id) => charOf.get(id) ?? (id >= 0x20202020 ? unpack(id) : "");

const name = (id) => typeIDToStringID(id);

export const DescValueType = Object.freeze({
  INTEGERTYPE: "DescValueType.INTEGERTYPE",
  DOUBLETYPE: "DescValueType.DOUBLETYPE",
  UNITDOUBLE: "DescValueType.UNITDOUBLE",
  STRINGTYPE: "DescValueType.STRINGTYPE",
  BOOLEANTYPE: "DescValueType.BOOLEANTYPE",
  ENUMERATEDTYPE: "DescValueType.ENUMERATEDTYPE",
  OBJECTTYPE: "DescValueType.OBJECTTYPE",
  REFERENCETYPE: "DescValueType.REFERENCETYPE",
  LISTTYPE: "DescValueType.LISTTYPE",
  CLASSTYPE: "DescValueType.CLASSTYPE",
});

export const ReferenceFormType = Object.freeze({
  CLASSTYPE: "ReferenceFormType.CLASSTYPE",
  ENUMERATED: "ReferenceFormType.ENUMERATED",
  IDENTIFIER: "ReferenceFormType.IDENTIFIER",
  INDEX: "ReferenceFormType.INDEX",
  NAME: "ReferenceFormType.NAME",
  OFFSET: "ReferenceFormType.OFFSET",
  PROPERTY: "ReferenceFormType.PROPERTY",
});

const T = DescValueType;

const encode = (entry) => {
  switch (entry.type) {
    case T.UNITDOUBLE:
      return { _unit: name(entry.unit), _value: entry.value };
    case T.ENUMERATEDTYPE:
      return { _enum: name(entry.enumType), _value: name(entry.value) };
    case T.OBJECTTYPE:
      return { _obj: name(entry.classID), ...entry.value.toJSON() };
    case T.REFERENCETYPE:
      return entry.value.toJSON();
    case T.LISTTYPE:
      return entry.value.toJSON();
    case T.CLASSTYPE:
      return { _class: name(entry.value) };
    default:
      return entry.value;
  }
};

const decode = (value) => {
  if (typeof value === "boolean") return { type: T.BOOLEANTYPE, value };
  if (typeof value === "string") return { type: T.STRINGTYPE, value };
  if (typeof value === "number") return { type: Number.isInteger(value) ? T.INTEGERTYPE : T.DOUBLETYPE, value };
  if (Array.isArray(value)) {
    if (value.length > 0 && value.every((item) => item && typeof item === "object" && ("_ref" in item || "_property" in item))) return { type: T.REFERENCETYPE, value: ActionReference.fromJSON(value) };
    return { type: T.LISTTYPE, value: ActionList.fromJSON(value) };
  }
  if (value && typeof value === "object") {
    if ("_unit" in value) return { type: T.UNITDOUBLE, unit: stringIDToTypeID(value._unit), value: Number(value._value) };
    if ("_enum" in value) return { type: T.ENUMERATEDTYPE, enumType: stringIDToTypeID(value._enum), value: stringIDToTypeID(value._value) };
    if ("_class" in value) return { type: T.CLASSTYPE, value: stringIDToTypeID(value._class) };
    const { _obj, ...rest } = value;
    return { type: T.OBJECTTYPE, classID: stringIDToTypeID(_obj ?? "object"), value: ActionDescriptor.fromJSON(rest) };
  }
  throw new TypeError(`${value} cannot be held in an action descriptor`);
};

const typed = (entry, type, what) => {
  if (entry === undefined) throw new Error(`${what}: no such key`);
  if (type !== undefined && entry.type !== type && !(type === T.DOUBLETYPE && entry.type === T.INTEGERTYPE)) throw new TypeError(`${what}: the value is ${entry.type}, not ${type}`);
  return entry;
};

function putters(store) {
  return {
    putInteger(key, value) {
      store(key, { type: T.INTEGERTYPE, value: Math.trunc(Number(value)) });
    },
    putLargeInteger(key, value) {
      store(key, { type: T.INTEGERTYPE, value: Math.trunc(Number(value)) });
    },
    putDouble(key, value) {
      store(key, { type: T.DOUBLETYPE, value: Number(value) });
    },
    putUnitDouble(key, unit, value) {
      store(key, { type: T.UNITDOUBLE, unit, value: Number(value) });
    },
    putString(key, value) {
      store(key, { type: T.STRINGTYPE, value: String(value) });
    },
    putBoolean(key, value) {
      store(key, { type: T.BOOLEANTYPE, value: Boolean(value) });
    },
    putEnumerated(key, enumType, value) {
      store(key, { type: T.ENUMERATEDTYPE, enumType, value });
    },
    putObject(key, classID, value) {
      store(key, { type: T.OBJECTTYPE, classID, value });
    },
    putReference(key, value) {
      store(key, { type: T.REFERENCETYPE, value });
    },
    putList(key, value) {
      store(key, { type: T.LISTTYPE, value });
    },
    putClass(key, value) {
      store(key, { type: T.CLASSTYPE, value });
    },
  };
}

function getters(read) {
  return {
    getType: (key) => typed(read(key), undefined, "getType").type,
    getInteger: (key) => typed(read(key), T.INTEGERTYPE, "getInteger").value,
    getLargeInteger: (key) => typed(read(key), T.INTEGERTYPE, "getLargeInteger").value,
    getDouble: (key) => typed(read(key), T.DOUBLETYPE, "getDouble").value,
    getUnitDoubleValue: (key) => typed(read(key), T.UNITDOUBLE, "getUnitDoubleValue").value,
    getUnitDoubleType: (key) => typed(read(key), T.UNITDOUBLE, "getUnitDoubleType").unit,
    getString: (key) => typed(read(key), T.STRINGTYPE, "getString").value,
    getBoolean: (key) => typed(read(key), T.BOOLEANTYPE, "getBoolean").value,
    getEnumerationType: (key) => typed(read(key), T.ENUMERATEDTYPE, "getEnumerationType").enumType,
    getEnumerationValue: (key) => typed(read(key), T.ENUMERATEDTYPE, "getEnumerationValue").value,
    getObjectType: (key) => typed(read(key), T.OBJECTTYPE, "getObjectType").classID,
    getObjectValue: (key) => typed(read(key), T.OBJECTTYPE, "getObjectValue").value,
    getReference: (key) => typed(read(key), T.REFERENCETYPE, "getReference").value,
    getList: (key) => typed(read(key), T.LISTTYPE, "getList").value,
    getClass: (key) => typed(read(key), T.CLASSTYPE, "getClass").value,
  };
}

export class ActionDescriptor {
  #entries = new Map();

  constructor() {
    Object.assign(
      this,
      putters((key, entry) => this.#entries.set(key, entry)),
      getters((key) => this.#entries.get(key)),
    );
  }

  get count() {
    return this.#entries.size;
  }

  get typename() {
    return "ActionDescriptor";
  }

  hasKey(key) {
    return this.#entries.has(key);
  }

  getKey(index) {
    const keys = [...this.#entries.keys()];
    if (index < 0 || index >= keys.length) throw new RangeError(`key index ${index} is out of range 0..${keys.length - 1}`);
    return keys[index];
  }

  erase(key) {
    this.#entries.delete(key);
  }

  clear() {
    this.#entries.clear();
  }

  isEqual(other) {
    return other instanceof ActionDescriptor && JSON.stringify(this.toJSON()) === JSON.stringify(other.toJSON());
  }

  toJSON() {
    const out = {};
    for (const [key, entry] of this.#entries) out[key === pack("null") ? "_target" : name(key)] = encode(entry);
    return out;
  }

  static fromJSON(value) {
    const descriptor = new ActionDescriptor();
    for (const [key, entry] of Object.entries(value ?? {})) {
      if (key === "_obj" || entry === undefined || entry === null) continue;
      descriptor.#entries.set(key === "_target" ? pack("null") : stringIDToTypeID(key), decode(entry));
    }
    return descriptor;
  }
}

export class ActionList {
  #items = [];

  constructor() {
    Object.assign(
      this,
      putters((_, entry) => this.#items.push(entry)),
      getters((index) => this.#items[index]),
    );
    for (const method of Object.keys(this).filter((key) => key.startsWith("put"))) {
      const put = this[method];
      this[method] = (...args) => put(null, ...args);
    }
  }

  get count() {
    return this.#items.length;
  }

  get typename() {
    return "ActionList";
  }

  clear() {
    this.#items.length = 0;
  }

  toJSON() {
    return this.#items.map(encode);
  }

  static fromJSON(values) {
    const list = new ActionList();
    for (const value of values) list.#items.push(decode(value));
    return list;
  }
}

export class ActionReference {
  #items = [];

  get typename() {
    return "ActionReference";
  }

  #put(item) {
    this.#items.push(item);
    return this;
  }

  putClass(classID) {
    this.#put({ form: ReferenceFormType.CLASSTYPE, classID });
  }

  putName(classID, value) {
    this.#put({ form: ReferenceFormType.NAME, classID, value: String(value) });
  }

  putIndex(classID, value) {
    this.#put({ form: ReferenceFormType.INDEX, classID, value: Number(value) });
  }

  putIdentifier(classID, value) {
    this.#put({ form: ReferenceFormType.IDENTIFIER, classID, value: Number(value) });
  }

  putOffset(classID, value) {
    this.#put({ form: ReferenceFormType.OFFSET, classID, value: Number(value) });
  }

  putEnumerated(classID, enumType, value) {
    this.#put({ form: ReferenceFormType.ENUMERATED, classID, enumType, value });
  }

  putProperty(classID, value) {
    this.#put({ form: ReferenceFormType.PROPERTY, classID, value });
  }

  #first(form) {
    const item = this.#items[0];
    if (item === undefined) throw new Error("the reference is empty");
    if (form !== undefined && item.form !== form) throw new TypeError(`the reference is ${item.form}, not ${form}`);
    return item;
  }

  getForm() {
    return this.#first().form;
  }

  getDesiredClass() {
    return this.#first().classID;
  }

  getName() {
    return this.#first(ReferenceFormType.NAME).value;
  }

  getIndex() {
    return this.#first(ReferenceFormType.INDEX).value;
  }

  getIdentifier() {
    return this.#first(ReferenceFormType.IDENTIFIER).value;
  }

  getOffset() {
    return this.#first(ReferenceFormType.OFFSET).value;
  }

  getEnumeratedType() {
    return this.#first(ReferenceFormType.ENUMERATED).enumType;
  }

  getEnumeratedValue() {
    return this.#first(ReferenceFormType.ENUMERATED).value;
  }

  getProperty() {
    return this.#first(ReferenceFormType.PROPERTY).value;
  }

  getContainer() {
    const rest = new ActionReference();
    rest.#items = this.#items.slice(1);
    return rest;
  }

  toJSON() {
    return this.#items.map((item) => {
      const ref = name(item.classID);
      switch (item.form) {
        case ReferenceFormType.NAME:
          return { _ref: ref, _name: item.value };
        case ReferenceFormType.INDEX:
          return { _ref: ref, _index: item.value };
        case ReferenceFormType.IDENTIFIER:
          return { _ref: ref, _id: item.value };
        case ReferenceFormType.OFFSET:
          return { _ref: ref, _offset: item.value };
        case ReferenceFormType.ENUMERATED:
          return { _ref: ref, _enum: name(item.enumType), _value: name(item.value) };
        case ReferenceFormType.PROPERTY:
          return ref === "property" ? { _property: name(item.value) } : { _ref: ref, _property: name(item.value) };
        default:
          return { _ref: ref };
      }
    });
  }

  static fromJSON(items) {
    const reference = new ActionReference();
    for (const item of items) {
      const classID = stringIDToTypeID(item._ref ?? "property");
      if ("_name" in item) reference.putName(classID, item._name);
      else if ("_index" in item) reference.putIndex(classID, item._index);
      else if ("_id" in item) reference.putIdentifier(classID, item._id);
      else if ("_offset" in item) reference.putOffset(classID, item._offset);
      else if ("_enum" in item) reference.putEnumerated(classID, stringIDToTypeID(item._enum), stringIDToTypeID(item._value));
      else if ("_property" in item) reference.putProperty(classID, stringIDToTypeID(item._property));
      else reference.putClass(classID);
    }
    return reference;
  }
}

export const eventJSON = (event, descriptor) => ({ _obj: typeIDToStringID(event), ...(descriptor ? descriptor.toJSON() : {}) });
