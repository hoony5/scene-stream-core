"""Independent accounting tests, no API calls."""
import unittest
from decimal import Decimal
from benchmark_openai import aggregate, cost, make_case

class BenchmarkTests(unittest.TestCase):
    def test_known_cost(self):
        self.assertEqual(cost({"input_tokens":1000,"output_tokens":20,
            "input_tokens_details":{"cached_tokens":100,"cache_write_tokens_details":{"ttl_30m_tokens":10}}}),Decimal("0.0002065"))
    def test_invalid_cached_usage(self):
        with self.assertRaises(ValueError):
            cost({"input_tokens":1,"output_tokens":0,"input_tokens_details":{"cached_tokens":2}})
    def test_no_usage_is_unknown_not_zero(self):
        r=aggregate([{"mode":"full","success":False,"usage":None,"cost_usd":None}])
        self.assertIsNone(r["full"]["estimated_cost_usd"])
        self.assertEqual(r["full"]["unmeasured_attempts"],1)
        self.assertIsNone(r["patch"]["estimated_cost_per_success_usd"])
    def test_success_cost_excludes_unknown_comparison(self):
        row={"mode":"full","success":True,"usage":{"input_tokens":100,"output_tokens":10},"cost_usd":"0.000032"}
        self.assertEqual(aggregate([row])["full"]["estimated_cost_per_success_usd"],"0.000032")
        self.assertIsNone(aggregate([row,{"mode":"full","success":False,"usage":None}])["full"]["estimated_cost_per_success_usd"])
    def test_fixture_contains_only_existing_candidate_ids(self):
        for d in (1,10,100):
            for i in range(4):
                prior,current,changed,candidates,criterion,target,expected=make_case(d,i)
                self.assertEqual(set(prior),set(current))
                self.assertEqual(len(candidates),4)
                self.assertIn(expected,candidates)
                self.assertEqual(set(changed),{k for k in prior if prior[k]!=current[k]})
if __name__=='__main__': unittest.main()
