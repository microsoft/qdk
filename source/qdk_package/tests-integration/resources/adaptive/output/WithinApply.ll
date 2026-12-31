@0 = internal constant [4 x i8] c"0_a\00"
@1 = internal constant [6 x i8] c"1_a0r\00"
@2 = internal constant [6 x i8] c"2_a1r\00"
@3 = internal constant [6 x i8] c"3_a2r\00"
@array0 = internal constant [2 x ptr] [ptr inttoptr (i64 1 to ptr), ptr inttoptr (i64 2 to ptr)]

define i64 @ENTRYPOINT__main() #0 {
block_0:
  %var_2 = alloca i64
  %var_12 = alloca i64
  %var_21 = alloca i64
  call void @__quantum__rt__initialize(ptr null)
  store i64 0, ptr %var_2
  br label %block_1
block_1:
  %var_3 = load i64, ptr %var_2
  %var_4 = icmp slt i64 %var_3, 2
  br i1 %var_4, label %block_2, label %block_3
block_2:
  %var_37 = load i64, ptr %var_2
  %var_38_offset_chk = icmp slt i64 %var_37, 0
  %var_38_offset = select i1 %var_38_offset_chk, i64 1, i64 0
  %var_38 = getelementptr [2 x ptr], ptr @array0, i64 %var_38_offset, i64 %var_37
  %var_5 = load ptr, ptr %var_38
  call void @X(ptr %var_5)
  %var_8 = add i64 %var_37, 1
  store i64 %var_8, ptr %var_2
  br label %block_1
block_3:
  call void @__quantum__qis__ccx__body(ptr inttoptr (i64 1 to ptr), ptr inttoptr (i64 2 to ptr), ptr inttoptr (i64 0 to ptr))
  store i64 1, ptr %var_12
  br label %block_4
block_4:
  %var_13 = load i64, ptr %var_12
  %var_14 = icmp sge i64 %var_13, 0
  br i1 %var_14, label %block_5, label %block_6
block_5:
  %var_15 = load i64, ptr %var_12
  %var_34_offset_chk = icmp slt i64 %var_15, 0
  %var_34_offset = select i1 %var_34_offset_chk, i64 1, i64 0
  %var_34 = getelementptr [2 x ptr], ptr @array0, i64 %var_34_offset, i64 %var_15
  %var_16 = load ptr, ptr %var_34
  call void @X__Adj(ptr %var_16)
  %var_35 = load i64, ptr %var_12
  %var_19 = add i64 %var_35, -1
  store i64 %var_19, ptr %var_12
  br label %block_4
block_6:
  call void @__quantum__qis__m__body(ptr inttoptr (i64 1 to ptr), ptr inttoptr (i64 0 to ptr))
  call void @__quantum__qis__m__body(ptr inttoptr (i64 2 to ptr), ptr inttoptr (i64 1 to ptr))
  call void @__quantum__qis__m__body(ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 2 to ptr))
  store i64 0, ptr %var_21
  br label %block_7
block_7:
  %var_22 = load i64, ptr %var_21
  %var_23 = icmp slt i64 %var_22, 2
  br i1 %var_23, label %block_8, label %block_9
block_8:
  %var_31 = load i64, ptr %var_21
  %var_32_offset_chk = icmp slt i64 %var_31, 0
  %var_32_offset = select i1 %var_32_offset_chk, i64 1, i64 0
  %var_32 = getelementptr [2 x ptr], ptr @array0, i64 %var_32_offset, i64 %var_31
  %var_24 = load ptr, ptr %var_32
  call void @Reset(ptr %var_24)
  %var_27 = add i64 %var_31, 1
  store i64 %var_27, ptr %var_21
  br label %block_7
block_9:
  call void @Reset(ptr inttoptr (i64 0 to ptr))
  call void @__quantum__rt__array_record_output(i64 3, ptr @0)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 0 to ptr), ptr @1)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 1 to ptr), ptr @2)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 2 to ptr), ptr @3)
  ret i64 0
}

declare void @__quantum__rt__initialize(ptr)

define internal void @X(ptr %var_7) {
block_10:
  call void @__quantum__qis__x__body(ptr %var_7)
  ret void
}

declare void @__quantum__qis__x__body(ptr)

declare void @__quantum__qis__ccx__body(ptr, ptr, ptr)

define internal void @X__Adj(ptr %var_18) {
block_11:
  call void @__quantum__qis__x__body(ptr %var_18)
  ret void
}

declare void @__quantum__qis__m__body(ptr, ptr) #1

define internal void @Reset(ptr %var_26) {
block_12:
  call void @__quantum__qis__reset__body(ptr %var_26)
  ret void
}

declare void @__quantum__qis__reset__body(ptr) #1

declare void @__quantum__rt__array_record_output(i64, ptr)

declare void @__quantum__rt__result_record_output(ptr, ptr)

attributes #0 = { "entry_point" "output_labeling_schema" "qir_profiles"="adaptive_profile" "required_num_qubits"="3" "required_num_results"="3" }
attributes #1 = { "irreversible" }
attributes #2 = { nofree nosync nounwind willreturn memory(argmem: read) }

; module flags

!llvm.module.flags = !{!0, !1, !2, !3, !4, !5, !6, !7, !8, !9}

!0 = !{i32 1, !"qir_major_version", i32 2}
!1 = !{i32 7, !"qir_minor_version", i32 1}
!2 = !{i32 1, !"dynamic_qubit_management", i1 false}
!3 = !{i32 1, !"dynamic_result_management", i1 false}
!4 = !{i32 5, !"int_computations", !{!"i64"}}
!5 = !{i32 5, !"float_computations", !{!"double"}}
!6 = !{i32 7, !"backwards_branching", i2 3}
!7 = !{i32 1, !"arrays", i1 true}
!8 = !{i32 1, !"ir_functions", i1 true}
!9 = !{i32 1, !"writable_results", i1 true}
