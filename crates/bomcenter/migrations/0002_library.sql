-- 仅移出库，不删除物料、流水、图片或工程行。实物数量与扣除工程占用后的可用量不同。
UPDATE parts SET in_library = 0 WHERE stock_qty <= 0 AND in_library = 1;
CREATE OR REPLACE FUNCTION sync_library_stock() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.stock_qty <= 0 THEN
        NEW.in_library := 0;
    ELSIF TG_OP = 'UPDATE' AND NEW.stock_qty IS DISTINCT FROM OLD.stock_qty THEN
        NEW.in_library := 1;
    END IF;
    RETURN NEW;
END;
$$;
DROP TRIGGER sync_library_stock ON parts;
CREATE TRIGGER sync_library_stock BEFORE INSERT OR UPDATE OF stock_qty, in_library ON parts
    FOR EACH ROW EXECUTE FUNCTION sync_library_stock();

-- 保留大小写区分毫和兆，统一微符号。耐压按基本单位 V 对比。
CREATE VIEW rated_parts AS
SELECT p.id, translate(regexp_replace(p.value, '[[:space:]]', '', 'g'), 'μµ', 'uu') AS spec,
       a.value_num AS volts
FROM parts p JOIN part_attributes a ON a.part_id = p.id
JOIN attribute_defs d ON d.id = a.attribute_id
WHERE d.key = 'voltage_rating' AND a.value_num > 0 AND p.value <> '';

-- 规格匹配仅供提示，不改变工程实际占用、扣减和引用。
CREATE VIEW library_projects AS
SELECT part_id, project_id FROM bom_items
UNION
SELECT stock.id, bi.project_id FROM rated_parts stock
JOIN rated_parts design ON design.spec = stock.spec AND design.volts = stock.volts
JOIN bom_items bi ON bi.part_id = design.id;
